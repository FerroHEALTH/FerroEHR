// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The release performance guard's load test.
//!
//! It drives one running FerroEHR over the openEHR ITS-REST API with a fixed
//! workload and writes what it measured as one JSON report. The workload is
//! the operations of the 4.x to 5.x throughput regression: composition create
//! and read, an AQL query with `CONTAINS`, and an AQL query ordered by a
//! context path.
//!
//! With `--audit` the run also measures the logging component (EHDS Annex II
//! 1.1): after the measured phase it waits for the access log to settle, counts
//! the access records of the measured window through ITI-81 (`_count=0`) per
//! operation id (`subtype`), compares them with the operations that ran, and
//! times paged ITI-81 retrievals over them. `scripts/perf/audit.sh` runs it with the log on and
//! off and turns the figures into the verdict on the stated claims.
//!
//! With `--alone <n>` the run then takes `n` operations of each kind one at a
//! time at a fixed rate, reported beside the mix and never judged: an operation
//! dearer in the mix and not alone waits behind the others there (#8471).
//!
//! No openEHR specification governs load testing: our own design. The
//! comparison against the previous release is `scripts/perf/compare.sh`.
//!
//! ```text
//! loadtest --out run.json
//! loadtest --base-url http://localhost:8080/ferroehr/rest/openehr/v1 --operations 4000 --out run.json
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, bail};
use clap::Parser;
use reqwest::header::{ACCEPT, CONTENT_TYPE, LOCATION};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::Serialize;
use tokio::task::JoinSet;

mod report;

use report::{AuditReport, OperationReport, Report, by_operation, millis, percentile};

/// The ADL 1.4 operational template every composition conforms to.
const TEMPLATE: &str = include_str!("../../../corpus/templates/ckm/vital-signs.opt");
/// The canonical JSON composition every write commits, its start time varied.
const COMPOSITION: &str = include_str!("../../../corpus/templates/ckm/vital-signs.example.json");
/// The context start time the example composition carries.
const EXAMPLE_START_TIME: &str = "2022-02-03T04:05:06Z";
/// 2026-01-01T00:00:00Z: the first start time a run writes, one minute apart after it.
const START_TIME_BASE: i64 = 1_767_225_600;

/// The query with a containment over every composition's observations.
const AQL_CONTAINS: &str = "SELECT c/uid/value, o/name/value \
     FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] \
     LIMIT 100";
/// The query ordered by a context path, newest first, one page.
const AQL_ORDER_BY: &str = "SELECT c/uid/value, c/context/start_time/value \
     FROM EHR e CONTAINS COMPOSITION c \
     ORDER BY c/context/start_time/value DESC \
     LIMIT 10";

/// The command line.
#[derive(Debug, Parser)]
#[command(
    version,
    about = "A fixed mixed ITS-REST and AQL workload against a running FerroEHR"
)]
struct Args {
    /// The ITS-REST base URL.
    #[arg(long, default_value = "http://localhost:8080/ferroehr/rest/openehr/v1")]
    base_url: String,
    /// The HTTP Basic user.
    #[arg(long, default_value = "ferroehr")]
    user: String,
    /// The HTTP Basic password.
    #[arg(long, default_value = "ferroehr")]
    password: String,
    /// EHRs created before the measured phase.
    #[arg(long, default_value_t = 20)]
    ehrs: usize,
    /// Compositions committed to each seeded EHR before the measured phase.
    #[arg(long, default_value_t = 10)]
    compositions_per_ehr: usize,
    /// Operations run, in the measured mix, before measuring starts.
    #[arg(long, default_value_t = 200)]
    warmup: usize,
    /// Operations measured.
    #[arg(long, default_value_t = 2000)]
    operations: usize,
    /// Concurrent workers.
    #[arg(long, default_value_t = 8)]
    workers: usize,
    /// Measure the access log too: count the measured window's records by
    /// action and time ITI-81 retrievals over them.
    #[arg(long)]
    audit: bool,
    /// The FHIR R4 base the ITI-81 retrieval is served under; by default the
    /// base URL with its `openehr/v1` suffix replaced by `fhir/r4`.
    #[arg(long)]
    fhir_url: Option<String>,
    /// ITI-81 pages fetched for the retrieval figures.
    #[arg(long, default_value_t = 50)]
    retrievals: usize,
    /// Records per ITI-81 page.
    #[arg(long, default_value_t = 50)]
    page_size: usize,
    /// Operations of each kind run alone after the mix, one at a time at a
    /// fixed rate, reported beside it; `0` runs none.
    #[arg(long, default_value_t = 0)]
    alone: usize,
    /// Where the JSON report is written.
    #[arg(long)]
    out: PathBuf,
}

/// How long after the start of one lone operation the next starts, so a kind's
/// own cost shows without the wait behind the others (#8471).
const ALONE_EVERY: Duration = Duration::from_millis(50);

/// One kind of operation in the measured mix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    CompositionCreate,
    CompositionRead,
    AqlContains,
    AqlOrderBy,
}

impl Op {
    /// The operation the `i`th slot of the mix runs: of every 20, six creates,
    /// eight reads, three containment queries and three ordered queries.
    fn at(i: usize) -> Self {
        match i % 20 {
            0..=5 => Self::CompositionCreate,
            6..=13 => Self::CompositionRead,
            14..=16 => Self::AqlContains,
            _ => Self::AqlOrderBy,
        }
    }

    /// Every kind, in the order of the mix.
    const ALL: [Self; 4] = [
        Self::CompositionCreate,
        Self::CompositionRead,
        Self::AqlContains,
        Self::AqlOrderBy,
    ];

    /// The operation's name in the report.
    fn name(self) -> &'static str {
        match self {
            Self::CompositionCreate => "composition_create",
            Self::CompositionRead => "composition_read",
            Self::AqlContains => "aql_contains",
            Self::AqlOrderBy => "aql_order_by",
        }
    }
}

/// The example composition split around its context start time.
#[derive(Debug)]
struct CompositionTemplate {
    before: String,
    after: String,
}

impl CompositionTemplate {
    /// Splits `text` at the start time value that follows its `start_time` key.
    fn parse(text: &str) -> anyhow::Result<Self> {
        let key = text
            .find("\"start_time\"")
            .ok_or_else(|| anyhow!("the example composition has no start_time"))?;
        let (_, rest) = text
            .split_at_checked(key)
            .ok_or_else(|| anyhow!("the start_time key is not at a character boundary"))?;
        let offset = rest.find(EXAMPLE_START_TIME).ok_or_else(|| {
            anyhow!("the example composition's start_time is not {EXAMPLE_START_TIME}")
        })?;
        let at = key.saturating_add(offset);
        let (before, tail) = text
            .split_at_checked(at)
            .ok_or_else(|| anyhow!("the start time offset is not a character boundary"))?;
        let (_, after) = tail
            .split_at_checked(EXAMPLE_START_TIME.len())
            .ok_or_else(|| anyhow!("the start time ends past the composition"))?;
        Ok(Self {
            before: before.to_owned(),
            after: after.to_owned(),
        })
    }

    /// The composition with the start time `minute` minutes after the base.
    fn render(&self, minute: i64) -> anyhow::Result<String> {
        let second = minute
            .checked_mul(60)
            .and_then(|s| s.checked_add(START_TIME_BASE))
            .ok_or_else(|| anyhow!("start time minute {minute} overflows"))?;
        let at = jiff::Timestamp::from_second(second)?;
        Ok(format!("{}{at}{}", self.before, self.after))
    }
}

/// The body of an AQL query request.
#[derive(Debug, Serialize)]
struct AqlRequest<'a> {
    q: &'a str,
}

/// The server under load and the records the workload reads.
#[derive(Debug)]
struct Target {
    client: Client,
    base: String,
    user: String,
    password: String,
    composition: CompositionTemplate,
    next_minute: AtomicI64,
    ehrs: Vec<String>,
    compositions: Vec<(String, String)>,
}

impl Target {
    /// An authenticated request to `path` below the base URL.
    fn request(&self, method: reqwest::Method, path: &str) -> RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.base))
            .basic_auth(&self.user, Some(&self.password))
    }

    /// Creates one EHR and returns its id.
    async fn create_ehr(&self) -> anyhow::Result<String> {
        let response = expect(
            "create EHR",
            self.request(reqwest::Method::POST, "/ehr")
                .header("Prefer", "return=minimal"),
            &[StatusCode::CREATED],
        )
        .await?;
        last_location_segment("create EHR", &response)
    }

    /// Uploads the operational template; a template already present is accepted.
    async fn upload_template(&self) -> anyhow::Result<()> {
        expect(
            "upload template",
            self.request(reqwest::Method::POST, "/definition/template/adl1.4")
                .header(CONTENT_TYPE, "application/xml")
                .body(TEMPLATE),
            &[
                StatusCode::CREATED,
                StatusCode::NO_CONTENT,
                StatusCode::CONFLICT,
            ],
        )
        .await?;
        Ok(())
    }

    /// Commits one composition to `ehr` and returns its version id.
    async fn create_composition(&self, ehr: &str) -> anyhow::Result<String> {
        let minute = self.next_minute.fetch_add(1, Ordering::Relaxed);
        let body = self.composition.render(minute)?;
        let response = expect(
            "create composition",
            self.request(reqwest::Method::POST, &format!("/ehr/{ehr}/composition"))
                .header(CONTENT_TYPE, "application/json")
                .header("Prefer", "return=minimal")
                .body(body),
            &[StatusCode::CREATED],
        )
        .await?;
        last_location_segment("create composition", &response)
    }

    /// Runs the `i`th slot of the mix and returns how long it took.
    async fn run(&self, i: usize) -> anyhow::Result<(Op, Duration)> {
        self.run_op(Op::at(i), i).await
    }

    /// Runs `op` on the records the `i`th slot uses and returns how long it
    /// took.
    async fn run_op(&self, op: Op, i: usize) -> anyhow::Result<(Op, Duration)> {
        let started = Instant::now();
        match op {
            Op::CompositionCreate => {
                let ehr = pick(&self.ehrs, i)?;
                self.create_composition(ehr).await?;
            }
            Op::CompositionRead => {
                let (ehr, uid) = pick(&self.compositions, i)?;
                let response = expect(
                    "read composition",
                    self.request(
                        reqwest::Method::GET,
                        &format!("/ehr/{ehr}/composition/{uid}"),
                    )
                    .header(ACCEPT, "application/json"),
                    &[StatusCode::OK],
                )
                .await?;
                response.bytes().await.context("read composition body")?;
            }
            Op::AqlContains | Op::AqlOrderBy => {
                let q = if op == Op::AqlContains {
                    AQL_CONTAINS
                } else {
                    AQL_ORDER_BY
                };
                let response = expect(
                    op.name(),
                    self.request(reqwest::Method::POST, "/query/aql")
                        .header(ACCEPT, "application/json")
                        .json(&AqlRequest { q }),
                    &[StatusCode::OK],
                )
                .await?;
                response
                    .bytes()
                    .await
                    .with_context(|| format!("{} body", op.name()))?;
            }
        }
        Ok((op, started.elapsed()))
    }
}

/// The element of `items` the `i`th slot uses.
fn pick<T>(items: &[T], i: usize) -> anyhow::Result<&T> {
    i.checked_rem(items.len())
        .and_then(|at| items.get(at))
        .ok_or_else(|| anyhow!("the seed produced nothing to pick from"))
}

/// Sends `request` and refuses any status outside `accepted`, naming the
/// status and the start of the body.
async fn expect(
    what: &str,
    request: RequestBuilder,
    accepted: &[StatusCode],
) -> anyhow::Result<Response> {
    let response = request
        .send()
        .await
        .with_context(|| format!("{what}: request failed"))?;
    let status = response.status();
    if accepted.contains(&status) {
        return Ok(response);
    }
    let body = response
        .text()
        .await
        .unwrap_or_else(|e| format!("<unreadable body: {e}>"));
    let start: String = body.chars().take(2000).collect();
    bail!("{what}: the server answered {status}: {start}")
}

/// The last path segment of the response's `Location` header.
fn last_location_segment(what: &str, response: &Response) -> anyhow::Result<String> {
    response
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|location| location.rsplit('/').next())
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("{what}: the answer carries no usable Location header"))
}

/// Runs slots `0..count` over `workers` concurrent workers and returns every
/// operation's duration, failing on the first refused operation.
async fn drive(
    target: &Arc<Target>,
    workers: usize,
    count: usize,
) -> anyhow::Result<Vec<(Op, Duration)>> {
    let next = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let mut set = JoinSet::new();
    for _ in 0..workers.max(1) {
        let target = Arc::clone(target);
        let next = Arc::clone(&next);
        let stop = Arc::clone(&stop);
        set.spawn(async move {
            let mut timings = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= count || stop.load(Ordering::Relaxed) {
                    return Ok(timings);
                }
                match target.run(i).await {
                    Ok(timing) => timings.push(timing),
                    Err(e) => {
                        stop.store(true, Ordering::Relaxed);
                        return Err(e);
                    }
                }
            }
        });
    }
    let mut all = Vec::with_capacity(count);
    while let Some(joined) = set.join_next().await {
        all.extend(joined.context("a worker panicked")??);
    }
    Ok(all)
}

/// Runs `count` operations of each kind, one kind after the other and one
/// operation at a time, each due [`ALONE_EVERY`] after the last one was.
async fn drive_alone(target: &Target, count: usize) -> anyhow::Result<Vec<(Op, Duration)>> {
    let mut timings = Vec::with_capacity(count.saturating_mul(Op::ALL.len()));
    for op in Op::ALL {
        let mut due = tokio::time::interval(ALONE_EVERY);
        due.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        for i in 0..count {
            due.tick().await;
            timings.push(target.run_op(op, i).await?);
        }
    }
    Ok(timings)
}

/// The code system of the ITS-REST operation id a record carries as its
/// `subtype` (the ITI-81 `subtype` token).
const OPERATION_SYSTEM: &str = "urn:openehr:its-rest:operation";

/// The operation ids whose records an operation writes: the AQL request body
/// the load test sends is served as `query_execute_adhoc_query_body`, and the
/// form without a body is counted too so a renamed route is never missed.
fn operation_ids(op: Op) -> &'static [&'static str] {
    match op {
        Op::CompositionCreate => &["composition_create"],
        Op::CompositionRead => &["composition_get"],
        Op::AqlContains | Op::AqlOrderBy => &[
            "query_execute_adhoc_query_body",
            "query_execute_adhoc_query",
        ],
    }
}

/// The name an operation is counted under in the audit report.
fn audit_key(op: Op) -> &'static str {
    match op {
        Op::CompositionCreate => "composition_create",
        Op::CompositionRead => "composition_get",
        Op::AqlContains | Op::AqlOrderBy => "query_execute_adhoc_query",
    }
}

/// The FHIR R4 base the ITI-81 retrieval is served under, derived from the
/// ITS-REST base when none is given.
fn fhir_base(base: &str, explicit: Option<&str>) -> anyhow::Result<String> {
    if let Some(url) = explicit {
        return Ok(url.trim_end_matches('/').to_owned());
    }
    base.strip_suffix("/openehr/v1")
        .map(|root| format!("{root}/fhir/r4"))
        .ok_or_else(|| anyhow!("{base} does not end in /openehr/v1; pass --fhir-url"))
}

/// The window from `from` on as an ITI-81 `date` bound, in whole seconds.
fn window_query(from: jiff::Timestamp) -> anyhow::Result<String> {
    let from = jiff::Timestamp::from_second(from.as_second())?;
    Ok(format!("date=ge{from}"))
}

/// The one member of a FHIR R4 `searchset` Bundle the count reads (FHIR R4
/// Bundle.total, the number of matches a `_count=0` search reports).
#[derive(Debug, serde::Deserialize)]
struct CountBundle {
    total: u64,
}

impl Target {
    /// An authenticated ITI-81 search below `fhir`.
    fn audit_search(&self, fhir: &str, query: &str) -> RequestBuilder {
        self.client
            .get(format!("{fhir}/AuditEvent?{query}"))
            .basic_auth(&self.user, Some(&self.password))
            .header(ACCEPT, "application/fhir+json")
    }

    /// The number of access records the window holds for operation `id`.
    async fn audit_total(&self, fhir: &str, window: &str, id: &str) -> anyhow::Result<u64> {
        let response = expect(
            "count access records",
            self.audit_search(
                fhir,
                &format!("{window}&subtype={OPERATION_SYSTEM}%7C{id}&_count=0"),
            ),
            &[StatusCode::OK],
        )
        .await?;
        let bundle: CountBundle = response.json().await.context("the count Bundle")?;
        Ok(bundle.total)
    }

    /// The window's records per counted operation.
    async fn audit_counts(
        &self,
        fhir: &str,
        window: &str,
    ) -> anyhow::Result<BTreeMap<&'static str, u64>> {
        let mut counts = BTreeMap::new();
        for op in [Op::CompositionCreate, Op::CompositionRead, Op::AqlContains] {
            let mut total = 0_u64;
            for id in operation_ids(op) {
                total = total.saturating_add(self.audit_total(fhir, window, id).await?);
            }
            counts.insert(audit_key(op), total);
        }
        Ok(counts)
    }

    /// Reads the counts until two readings a second apart agree, which is when
    /// the asynchronous access log has written what the server served.
    async fn audit_settled(
        &self,
        fhir: &str,
        window: &str,
    ) -> anyhow::Result<(BTreeMap<&'static str, u64>, Duration)> {
        let started = Instant::now();
        let mut previous = None;
        loop {
            let counts = self.audit_counts(fhir, window).await?;
            if previous.as_ref() == Some(&counts) {
                return Ok((counts, started.elapsed()));
            }
            if started.elapsed() > Duration::from_secs(120) {
                bail!("the access record counts did not settle within 120 s: {counts:?}");
            }
            previous = Some(counts);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Fetches one ITI-81 page of the window's composition reads and returns
    /// how long it took.
    async fn audit_page(
        &self,
        fhir: &str,
        window: &str,
        page_size: usize,
        offset: usize,
    ) -> anyhow::Result<Duration> {
        let started = Instant::now();
        let response = expect(
            "retrieve access records",
            self.audit_search(
                fhir,
                &format!(
                    "{window}&subtype={OPERATION_SYSTEM}%7Ccomposition_get\
                     &_count={page_size}&_offset={offset}"
                ),
            ),
            &[StatusCode::OK],
        )
        .await?;
        response.bytes().await.context("the retrieved Bundle")?;
        Ok(started.elapsed())
    }
}

/// Counts the measured window's records per operation once they settle,
/// compares them with what ran, then times `retrievals` ITI-81 pages over them.
async fn measure_audit(
    target: &Target,
    fhir: &str,
    window: &str,
    timings: &[(Op, Duration)],
    retrievals: usize,
    page_size: usize,
) -> anyhow::Result<AuditReport> {
    let mut operations_by_operation: BTreeMap<&'static str, u64> = BTreeMap::new();
    for (op, _) in timings {
        *operations_by_operation.entry(audit_key(*op)).or_default() += 1;
    }
    let (records_by_operation, settled) = target.audit_settled(fhir, window).await?;
    let count = |map: &BTreeMap<&'static str, u64>, key| map.get(key).copied().unwrap_or(0);
    let complete = ["composition_create", "composition_get"]
        .into_iter()
        .all(|key| count(&records_by_operation, key) == count(&operations_by_operation, key))
        && count(&records_by_operation, "query_execute_adhoc_query")
            >= count(&operations_by_operation, "query_execute_adhoc_query");
    let reads =
        usize::try_from(count(&records_by_operation, "composition_get")).context("read count")?;
    let pages = reads.div_ceil(page_size.max(1)).max(1);
    let mut retrieval = Vec::with_capacity(retrievals);
    for i in 0..retrievals.max(1) {
        let offset = i.checked_rem(pages).unwrap_or(0).saturating_mul(page_size);
        retrieval.push(target.audit_page(fhir, window, page_size, offset).await?);
    }
    retrieval.sort_unstable();
    Ok(AuditReport {
        records_by_operation,
        operations_by_operation,
        complete,
        settled_after_seconds: settled.as_secs_f64(),
        retrieval: OperationReport {
            count: retrieval.len(),
            p50_ms: millis(percentile(&retrieval, 50)),
            p95_ms: millis(percentile(&retrieval, 95)),
            p99_ms: millis(percentile(&retrieval, 99)),
        },
        page_size,
    })
}

/// Seeds the server, runs the warm-up and the measured phase, and writes the report.
async fn run(args: Args) -> anyhow::Result<()> {
    let client = Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .context("build the HTTP client")?;
    let mut target = Target {
        client,
        base: args.base_url.trim_end_matches('/').to_owned(),
        user: args.user,
        password: args.password,
        composition: CompositionTemplate::parse(COMPOSITION)?,
        next_minute: AtomicI64::new(0),
        ehrs: Vec::new(),
        compositions: Vec::new(),
    };
    target.upload_template().await?;
    for _ in 0..args.ehrs.max(1) {
        let ehr = target.create_ehr().await?;
        for _ in 0..args.compositions_per_ehr.max(1) {
            let uid = target.create_composition(&ehr).await?;
            target.compositions.push((ehr.clone(), uid));
        }
        target.ehrs.push(ehr);
    }
    let target = Arc::new(target);
    drive(&target, args.workers, args.warmup)
        .await
        .context("warm-up")?;
    let fhir = fhir_base(&target.base, args.fhir_url.as_deref())?;
    // The seed and the warm-up are written to the log asynchronously, so the
    // measured window opens only once their records have settled, a second
    // later than the last of them.
    if args.audit {
        let seed = window_query(jiff::Timestamp::UNIX_EPOCH)?;
        target
            .audit_settled(&fhir, &seed)
            .await
            .context("the seed's access log")?;
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
    let window_from = jiff::Timestamp::now();
    let started = Instant::now();
    let timings = drive(&target, args.workers, args.operations)
        .await
        .context("measured phase")?;
    let mut report = Report::new(args.workers, &timings, started.elapsed())?;
    if args.audit {
        let window = window_query(window_from)?;
        report.audit = Some(
            measure_audit(
                &target,
                &fhir,
                &window,
                &timings,
                args.retrievals,
                args.page_size,
            )
            .await
            .context("the access log")?,
        );
    }
    if args.alone > 0 {
        let timings = drive_alone(&target, args.alone)
            .await
            .context("the operations alone")?;
        report.alone = Some(by_operation(&timings));
    }
    let json = serde_json::to_string_pretty(&report).context("serialise the report")?;
    tokio::fs::write(&args.out, json)
        .await
        .with_context(|| format!("write {}", args.out.display()))?;
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    run(Args::parse()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mix_holds_six_creates_eight_reads_and_three_of_each_query_per_twenty() {
        let ops: Vec<Op> = (0..20).map(Op::at).collect();
        let count = |op| ops.iter().filter(|o| **o == op).count();
        assert_eq!(count(Op::CompositionCreate), 6);
        assert_eq!(count(Op::CompositionRead), 8);
        assert_eq!(count(Op::AqlContains), 3);
        assert_eq!(count(Op::AqlOrderBy), 3);
        assert_eq!(Op::at(20), Op::at(0));
    }

    #[test]
    fn the_example_composition_takes_a_new_context_start_time() {
        let template = CompositionTemplate::parse(COMPOSITION).unwrap();
        let rendered = template.render(61).unwrap();
        assert!(
            rendered.contains("\"value\": \"2026-01-01T01:01:00Z\""),
            "{rendered}"
        );
        assert_eq!(
            rendered.matches(EXAMPLE_START_TIME).count(),
            COMPOSITION.matches(EXAMPLE_START_TIME).count() - 1
        );
        assert_eq!(rendered.len(), COMPOSITION.len());
    }

    #[test]
    fn the_fhir_base_follows_the_its_rest_base() {
        assert_eq!(
            fhir_base("http://localhost:8080/ferroehr/rest/openehr/v1", None).unwrap(),
            "http://localhost:8080/ferroehr/rest/fhir/r4"
        );
        assert_eq!(
            fhir_base("http://h/x", Some("http://h/fhir/r4/")).unwrap(),
            "http://h/fhir/r4"
        );
        assert!(fhir_base("http://h/x", None).is_err());
    }

    #[test]
    fn the_window_opens_on_a_whole_second() {
        let from: jiff::Timestamp = "2026-10-28T10:00:00.700Z".parse().unwrap();
        assert_eq!(window_query(from).unwrap(), "date=ge2026-10-28T10:00:00Z");
    }

    #[test]
    fn each_operation_is_counted_under_its_operation_id() {
        assert_eq!(operation_ids(Op::CompositionCreate), ["composition_create"]);
        assert_eq!(operation_ids(Op::CompositionRead), ["composition_get"]);
        assert_eq!(audit_key(Op::AqlContains), audit_key(Op::AqlOrderBy));
        assert!(operation_ids(Op::AqlOrderBy).contains(&"query_execute_adhoc_query_body"));
    }

    #[test]
    fn a_composition_without_a_start_time_is_refused() {
        assert!(CompositionTemplate::parse("{\"_type\":\"COMPOSITION\"}").is_err());
    }

    #[test]
    fn the_percentile_is_the_nearest_rank() {
        let sorted: Vec<Duration> = (1..=100).map(Duration::from_millis).collect();
        assert_eq!(percentile(&sorted, 95), Some(Duration::from_millis(95)));
        assert_eq!(percentile(&sorted, 50), Some(Duration::from_millis(50)));
        assert_eq!(percentile(&sorted[..1], 95), Some(Duration::from_millis(1)));
        assert_eq!(percentile(&[], 95), None);
    }

    #[test]
    fn the_report_divides_the_operations_by_the_elapsed_time() {
        let timings: Vec<(Op, Duration)> = (0..40)
            .map(|i| (Op::at(i), Duration::from_millis(10)))
            .collect();
        let report = Report::new(4, &timings, Duration::from_secs(2)).unwrap();
        assert_eq!(report.operations, 40);
        assert!((report.throughput_ops_per_second - 20.0).abs() < 1e-9);
        assert_eq!(
            report.by_operation.get("composition_read").map(|r| r.count),
            Some(16)
        );
    }
}
