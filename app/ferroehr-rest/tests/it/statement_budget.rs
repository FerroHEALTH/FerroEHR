// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statement budget of an AQL request (#5885): the round trips the
//! request sends and the statements `PostgreSQL` runs nested in them, in its
//! functions, triggers and foreign-key checks, held to a stated budget for a
//! single-EHR query and a population query over the assembled router with the
//! access evaluator, the audit drain and the local access log.
//!
//! The round trips are counted in process: every statement sqlx sends inside
//! the request's span (`sqlx::query` events). The nested statements are read
//! from `pg_stat_statements` with `track = all` for the test's own database,
//! so the server loads the module (`shared_preload_libraries`), as the testkit
//! container and CI's server do. The chainer runs on the audit runtime beside
//! the requests and batches what they wrote, so its nested statements are
//! budgeted per round, and the requests' per request.
//! The harness starts the `LISTEN` sessions of the copies as the server does
//! ([`served`]), so a request sends what a request of a running server sends:
//! its own read, its record, and the two indexed reads that confirm the
//! copies its decision rests on (#6048).
//! No openEHR spec governs the statements of a request: our own design.

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use tracing::Instrument as _;
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;

use crate::access_evaluator_http::{app, app_over, ehr_with_composition, send};
use crate::common::BASE;
use ferroehr::db::pool::SESSION_SETUP_SPAN;
use ferroehr::policy_register::listen::Listened;

mod brin;
mod care;
mod care_query;
mod commits;
mod cpu;
mod entry;
mod hold;
mod intake;
mod log_pages;
mod on_18;
mod paths;
mod planning;
mod settings;
mod wal;
mod wire;

/// Whether `pool`'s server is `PostgreSQL` 19 or newer.
async fn on_19(pool: &PgPool) -> bool {
    sqlx::query_scalar::<_, i32>("SELECT current_setting('server_version_num')::int")
        .fetch_one(pool)
        .await
        .expect("the server version reads")
        >= 190_000
}

/// The assembled router of [`app`] as a server runs it: with the `LISTEN`
/// session of every copy this replica holds connected
/// (`ferroehr-server` `policy::listen`), so a copy is read when its
/// revision moved and not on every request.
async fn served() -> (
    testkit::TestDb,
    PgPool,
    Arc<ferroehr::service::FerroEhrService>,
    Router,
) {
    let (db, pool, svc, app) = Box::pin(app()).await;
    listening(&db, &svc).await;
    (db, pool, svc, app)
}

/// [`served`] over a database on the isolated cluster (`testkit::isolated`),
/// for a test that reads the cluster's WAL, whose commit records name no
/// database (#7198).
async fn served_alone() -> (
    testkit::TestDb,
    PgPool,
    Arc<ferroehr::service::FerroEhrService>,
    Router,
) {
    let db = testkit::isolated::db()
        .await
        .expect("an isolated testkit database");
    let pool = db.pool();
    let (db, pool, svc, app) =
        Box::pin(app_over(crate::party_binding_http::mapping(), db, pool)).await;
    listening(&db, &svc).await;
    (db, pool, svc, app)
}

/// The domain pools over the database `url`, each built as the server builds
/// it (`ferroehr::db::connect_domains`) and holding one connection it keeps,
/// so every request meets the connection the warm-up prepared.
async fn kept_pools(url: &str) -> ferroehr::db::domain::DomainPools {
    let settings = ferroehr::db::DbConfig {
        max_connections: Some(1),
        min_connections: Some(1),
        ..ferroehr::db::DbConfig::new(url)
    };
    ferroehr::db::connect_domains(&settings)
        .await
        .expect("the domain pools connect")
}

/// The channel of the copy [`listening_at`] adds to the server's `LISTEN` session.
const BARRIER: &str = "statement_budget_barrier";

/// What brings a server to rest between two measured requests
/// ([`BackgroundWork::settle`]).
struct BackgroundWork {
    /// The domain pools, of one kept connection each.
    pools: ferroehr::db::domain::DomainPools,
    /// The service whose caches the requests fill.
    svc: Arc<ferroehr::service::FerroEhrService>,
    /// A pool that reaches the database directly.
    pool: PgPool,
    /// The copy on [`BARRIER`], which holds nothing.
    barrier: Arc<Listened>,
}

impl BackgroundWork {
    /// [`settled`] over the parts of this server.
    async fn settle(&self) {
        settled(&self.pool, &self.barrier, &self.svc).await;
    }
}

/// Waits until nothing the previous request started is left: the access log
/// is drained, every change it announced has reached the copies, and the
/// caches' upkeep has applied its reads and writes.
///
/// The server's one `LISTEN` session hears the notifications of a database in
/// commit order and drops what each names before it hears the next, so the
/// `barrier` is heard after every announcement committed before it.
async fn settled(pool: &PgPool, barrier: &Listened, svc: &ferroehr::service::FerroEhrService) {
    drained(pool).await;
    // NOTE: PostgreSQL 18 NOTIFY (sql-notify): "messages from different transactions are
    // delivered in the order in which the transactions committed".
    let heard = barrier.notifications();
    sqlx::query("SELECT /* statement_budget_own */ pg_notify($1, '')")
        .bind(BARRIER)
        .execute(pool)
        .await
        .expect("the barrier is announced");
    assert!(
        barrier
            .notified_after(heard, std::time::Duration::from_secs(10))
            .await,
        "the server's listener hears the barrier"
    );
    svc.upkeep().await;
}

/// [`served`] over domain pools of one kept connection each ([`kept_pools`]),
/// with the [`BackgroundWork`] that settles it.
async fn steady() -> (
    testkit::TestDb,
    PgPool,
    Arc<ferroehr::service::FerroEhrService>,
    Router,
    BackgroundWork,
) {
    let (db, pool) = crate::common::migrated_pool().await;
    let pools = kept_pools(db.url()).await;
    let (db, pool, svc, app) = Box::pin(crate::access_evaluator_http::app_over_pools(
        crate::party_binding_http::mapping(),
        db,
        pool,
        &pools,
    ))
    .await;
    let work = BackgroundWork {
        pools,
        svc: Arc::clone(&svc),
        pool: pool.clone(),
        barrier: listening_at(db.url(), &svc).await,
    };
    (db, pool, svc, app, work)
}

/// [`steady`] with every connection of the server, its `LISTEN` sessions
/// included, through a [`wire::Wire`] relay that counts the bytes each
/// statement moves; the pool it returns reaches the database directly, so
/// the test's own reads are not counted.
async fn wired() -> (
    testkit::TestDb,
    PgPool,
    Arc<ferroehr::service::FerroEhrService>,
    Router,
    BackgroundWork,
    wire::Wire,
) {
    let (db, direct) = crate::common::migrated_pool().await;
    let options = direct.connect_options();
    let wire = wire::Wire::start(&options).await;
    let relayed = sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .min_connections(0)
        .connect_lazy_with(wire.options(&options));
    let relayed_url = wire.url(db.url());
    let pools = kept_pools(&relayed_url).await;
    let (db, _, svc, app) = Box::pin(crate::access_evaluator_http::app_over_pools(
        crate::party_binding_http::mapping(),
        db,
        relayed,
        &pools,
    ))
    .await;
    let work = BackgroundWork {
        pools,
        svc: Arc::clone(&svc),
        pool: direct.clone(),
        barrier: listening_at(&relayed_url, &svc).await,
    };
    (db, direct, svc, app, work, wire)
}

/// Connects the `LISTEN` session of every copy `svc` holds over the database
/// of `db`, as `ferroehr-server` `policy::listen` does, waits until each
/// one listens, and starts the caches' upkeep as the server does.
async fn listening(db: &testkit::TestDb, svc: &Arc<ferroehr::service::FerroEhrService>) {
    drop(listening_at(db.url(), svc).await);
}

/// [`listening`] over the database URL `url`, with a copy on [`BARRIER`] on the
/// same session, which it returns.
async fn listening_at(url: &str, svc: &Arc<ferroehr::service::FerroEhrService>) -> Arc<Listened> {
    drop(svc.spawn_upkeep());
    let barrier = Arc::new(Listened::new(
        BARRIER,
        ferroehr::db::domain::Domain::Clinical,
    ));
    let listened: Vec<_> = svc
        .policy_listeners()
        .into_iter()
        .map(|(_, listened)| listened)
        .chain([Arc::clone(&barrier)])
        .collect();
    ferroehr::policy_register::listen::Listeners::new(&ferroehr::db::DbConfig::new(url), &listened)
        .expect("the test DSN parses")
        .spawn();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !listened.iter().all(|listened| listened.is_listening()) {
        assert!(
            std::time::Instant::now() < deadline,
            "the listeners connect"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    barrier
}

/// The EHRs the population query serves, each with one composition.
const EHRS: u64 = 5;

/// The measured requests of each kind.
const REQUESTS: u64 = 20;

/// The span the counted round trips are sent in.
pub(crate) const REQUEST_SPAN: &str = "statement_budget_request";

/// The marker of the test's own reads, left out of the count, which each
/// of them carries as a comment.
const OWN: &str = "statement_budget_own";

/// What the check of a policy listener reads, left out of the count: the
/// listener sends it on its own clock, whatever request is measured (#8944).
const LISTENER_CHECK: &str = "pg_listening_channels";

/// The openings of the nested statements of a chainer round's release of
/// the records the committed writes held (#5762, #6242): the removal of the
/// access log's holds and of the system records' holds.
const RELEASE_INNER: [&str; 2] = [
    "WITH released AS ( DELETE FROM audit.access_log_hold",
    "WITH released AS ( DELETE FROM audit.audit_event_hold",
];

/// The openings of the statements nested in a token resolution (#6633): the
/// writers' hold on the search tokens and the token statement.
const TOKENS_INNER: [&str; 2] = [
    "SELECT pg_catalog.pg_advisory_xact_lock_shared",
    "WITH input AS ( SELECT i.rec, i.parameter",
];

/// The nested statements of one token resolution, one for each of
/// [`TOKENS_INNER`].
const FRONTIER_TOKENS: u64 = 2;

/// The opening of the token resolution a system record's write sends.
const RESOLVE: &str = "SELECT t.tokens FROM audit.search_tokens_of";

/// The nested statements the background rounds ran in a window: the
/// chainer's releases, and the token resolutions beyond the `requested` ones
/// the window's requests sent themselves (#6819). Each is counted as the
/// window holds its nested statements, never as its top-level call times
/// their number: a round the window's reset or read splits has only some of
/// them in the window (#7228).
fn background(statements: &[Counted], requested: u64) -> u64 {
    inner(statements, &RELEASE_INNER)
        + inner(statements, &TOKENS_INNER).saturating_sub(requested * FRONTIER_TOKENS)
}

/// The calls of the nested statements that start with one of `heads`.
fn inner(statements: &[Counted], heads: &[&str]) -> u64 {
    statements
        .iter()
        .filter(|s| !s.toplevel && heads.iter().any(|head| s.query.starts_with(head)))
        .map(|s| s.calls)
        .sum()
}

/// Whether a `sqlx::query` event sent a token resolution, read without an
/// allocation on the measured thread.
#[derive(Default)]
struct Resolves(bool);

impl tracing::field::Visit for Resolves {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "db.statement" {
            self.0 |= value.trim_start().starts_with(RESOLVE);
        }
    }

    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
}

/// Whether `event` sent a token resolution.
fn resolves(event: &tracing::Event<'_>) -> bool {
    let mut seen = Resolves::default();
    event.record(&mut seen);
    seen.0
}
/// The budget of one kind of request: its round trips, and the statements
/// nested in them.
struct Budget {
    /// What the request is.
    name: &'static str,
    /// The AQL body of the request, given the EHR it is pinned to.
    body: fn(&str) -> String,
    /// Whether the request names that EHR as `ehr_id` beside its text.
    named: bool,
    /// The EHRs one request serves.
    served: u64,
    /// The round trips one request sends.
    round_trips: u64,
    /// The statements nested in one request's round trips, however many
    /// entries it writes: an entry runs none of its own (#5887).
    nested: u64,
}

const BUDGETS: [Budget; 3] = [
    Budget {
        name: "single-EHR AQL",
        body: single,
        named: false,
        served: 1,
        round_trips: 1,
        nested: 4,
    },
    // Whether the EHR exists and what holds of its whole record are one statement (#8896).
    Budget {
        name: "AQL whose request names its EHR",
        body: |_| {
            json!({ "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c" }).to_string()
        },
        named: true,
        served: 1,
        round_trips: 2,
        nested: 4,
    },
    Budget {
        name: "population AQL",
        body: population,
        named: false,
        served: EHRS,
        round_trips: 3,
        nested: 4,
    },
];

/// The single-EHR query of the capacity harness's shape: pinned to `ehr`.
fn single(ehr: &str) -> String {
    json!({
        "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr",
        "query_parameters": { "ehr": ehr },
    })
    .to_string()
}

/// The population query of the performance gate.
fn population(_: &str) -> String {
    json!({ "q": "SELECT e/ehr_id/value FROM EHR e LIMIT 20" }).to_string()
}

/// Counts the `sqlx::query` events sent inside a [`REQUEST_SPAN`] span and
/// outside a connection's session setup, and the token resolutions among
/// them.
#[derive(Clone, Default)]
pub(crate) struct RoundTrips(Arc<AtomicU64>, Arc<AtomicU64>);

impl RoundTrips {
    /// The round trips counted so far.
    pub(crate) fn sent(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

impl<S> tracing_subscriber::Layer<S> for RoundTrips
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        if event.metadata().target() != "sqlx::query" {
            return;
        }
        let Some(scope) = ctx.event_scope(event) else {
            return;
        };
        let names: Vec<&str> = scope.map(|span| span.name()).collect();
        // A new connection's session setup is the pool's work (#5899).
        if names.contains(&REQUEST_SPAN) && !names.contains(&SESSION_SETUP_SPAN) {
            self.0.fetch_add(1, Ordering::Relaxed);
            if resolves(event) {
                self.1.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// One statement `pg_stat_statements` counted.
struct Counted {
    toplevel: bool,
    calls: u64,
    query: String,
}

/// The statements of the test's database since the last reset, its own reads
/// left out.
async fn counted(pool: &PgPool) -> Vec<Counted> {
    let rows: Vec<(bool, i64, String)> = sqlx::query_as(
        "SELECT toplevel, calls, regexp_replace(query, '\\s+', ' ', 'g') FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND query NOT LIKE '%pg_stat_statements%' AND query NOT LIKE '%' || $1 || '%' \
         AND query NOT LIKE '%' || $2 || '%' \
         ORDER BY toplevel DESC, calls DESC, query",
    )
    .bind(OWN)
    .bind(LISTENER_CHECK)
    .fetch_all(pool)
    .await
    .expect("pg_stat_statements reads");
    rows.into_iter()
        .map(|(toplevel, calls, query)| Counted {
            toplevel,
            calls: u64::try_from(calls).expect("a count"),
            query,
        })
        .collect()
}

/// The calls of the top-level statements that start with `prefix`.
fn calls(statements: &[Counted], prefix: &str) -> u64 {
    statements
        .iter()
        .filter(|s| s.toplevel && s.query.starts_with(prefix))
        .map(|s| s.calls)
        .sum()
}

/// The ledger of `statements`, one line per statement.
fn ledger(statements: &[Counted]) -> String {
    let mut out = String::new();
    for s in statements {
        let level = if s.toplevel { "top" } else { "nested" };
        let text: String = s.query.chars().take(160).collect();
        writeln!(out, "{level:>6} {:>5}  {text}", s.calls).expect("a String takes the line");
    }
    out
}

/// Waits until the chainer released every held record of either log.
async fn drained(pool: &PgPool) {
    for _ in 0..400 {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT /* statement_budget_own */ (SELECT count(*) FROM audit.access_log_hold) \
             + (SELECT count(*) FROM audit.audit_event_hold)",
        )
        .fetch_one(pool)
        .await
        .expect("the intake reads");
        if waiting == 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the chainer did not release the held records");
}

/// The access-log entries in the log.
async fn entries(pool: &PgPool) -> u64 {
    let count: i64 = sqlx::query_scalar(
        "SELECT /* statement_budget_own */ count(*) FROM audit.access_log_record",
    )
    .fetch_one(pool)
    .await
    .expect("the log reads");
    u64::try_from(count).expect("a count")
}

/// Sends `requests` queries of `budget` as the nurse inside the request
/// span, pinned to each of `ehrs` in turn.
async fn query(app: &Router, budget: &Budget, ehrs: &[String], requests: u64) {
    for (_, ehr) in (0..requests).zip(ehrs.iter().cycle()) {
        let named = if budget.named {
            format!("?ehr_id={ehr}")
        } else {
            String::new()
        };
        let (status, body) = send(
            app,
            "POST",
            &format!("{BASE}/query/aql{named}"),
            "nurse",
            None,
            Some(("application/json", (budget.body)(ehr))),
        )
        .instrument(tracing::info_span!(REQUEST_SPAN))
        .await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", budget.name);
        let rows = serde_json::from_str::<Value>(&body).expect("a RESULT_SET")["rows"]
            .as_array()
            .map_or(0, Vec::len);
        assert_eq!(
            u64::try_from(rows).expect("a count"),
            budget.served,
            "{}: one row per served EHR: {body}",
            budget.name
        );
    }
}

/// Each AQL request stays within its round trips and its nested statements.
#[tokio::test]
async fn an_aql_request_stays_within_its_statement_budget() {
    let round_trips = RoundTrips::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(round_trips.clone()));
    // The budgets count what a release build does, without the debug reference cells.
    ferroehr::aql::sql::without_reference_cells();
    let (_db, pool, _svc, app) = Box::pin(served()).await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect(
            "pg_stat_statements: the server loads it (shared_preload_libraries); a testkit \
             container started before #5885 does not: docker rm -f ferroehr-testkit-pg19",
        );
    testkit::statements::require_counting(&pool)
        .await
        .expect("the server counts nested statements");
    let mut ehrs = Vec::new();
    for _ in 0..EHRS {
        ehrs.push(ehr_with_composition(&app).await.0);
    }
    let mut report = String::new();
    let mut over = false;
    for budget in &BUDGETS {
        query(&app, budget, &ehrs, EHRS).await;
        drained(&pool).await;
        let before = entries(&pool).await;
        let evicted = testkit::statements::statement_window(&pool)
            .await
            .expect("the statement counts reset");
        let sent_before = round_trips.0.load(Ordering::Relaxed);
        query(&app, budget, &ehrs, REQUESTS).await;
        let sent = round_trips.0.load(Ordering::Relaxed) - sent_before;
        drained(&pool).await;
        let statements = counted(&pool).await;
        testkit::statements::assert_statements_kept(&pool, evicted)
            .await
            .expect("no statement evicted while the test counted them");
        let written = entries(&pool).await - before;
        let nested: u64 = statements
            .iter()
            .filter(|s| !s.toplevel)
            .map(|s| s.calls)
            .sum();
        assert!(sent > 0, "{}: the round trips are counted", budget.name);
        assert_eq!(
            written,
            REQUESTS * (budget.served + 1),
            "{}: an entry per served EHR and one for the query",
            budget.name
        );
        writeln!(
            report,
            "{}: {sent} round trips over {REQUESTS} requests (budget {} each); {nested} nested \
             statements (budget {} per request), {written} entries written\n{}",
            budget.name,
            budget.round_trips,
            budget.nested,
            ledger(&statements),
        )
        .expect("a String takes the report");
        over |= sent > REQUESTS * budget.round_trips || nested > REQUESTS * budget.nested;
    }
    assert!(!over, "a request exceeds its statement budget:\n{report}");
    eprintln!("{report}");
}

/// A request that opens a new connection counts only what it sends: the
/// connection's session setup is the pool's (#5899).
#[tokio::test]
async fn a_new_connections_session_setup_is_not_a_round_trip() {
    let round_trips = RoundTrips::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(round_trips.clone()));
    let (_db, pool) = crate::common::migrated_pool().await;
    let fresh = ferroehr::db::domain_pool_from(&pool, ferroehr::db::domain::Domain::Clinical);
    async {
        sqlx::query("SELECT 1")
            .execute(&fresh)
            .await
            .expect("a statement on a new connection");
        sqlx::query("SELECT 1")
            .execute(&fresh)
            .await
            .expect("a statement on the kept connection");
    }
    .instrument(tracing::info_span!(REQUEST_SPAN))
    .await;
    assert_eq!(
        round_trips.0.load(Ordering::Relaxed),
        2,
        "the two statements, and not the new connection's session setup"
    );
}

/// The read of the access settings classes a query's condition is judged
/// from (`storage::access_projection::every_class`).
const SETTINGS_READ: &str = "SELECT id, settings::text AS settings FROM access_class";

/// The settings reads of `requests` queries `body` sends as the nurse, each
/// answering `200`.
async fn settings_reads(app: &Router, pool: &PgPool, body: &str, requests: u64) -> u64 {
    let evicted = testkit::statements::statement_window(pool)
        .await
        .expect("the statement counts reset");
    for _ in 0..requests {
        let (status, answer) = send(
            app,
            "POST",
            &format!("{BASE}/query/aql"),
            "nurse",
            None,
            Some(("application/json", body.to_owned())),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}: {answer}");
    }
    let statements = counted(pool).await;
    testkit::statements::assert_statements_kept(pool, evicted)
        .await
        .expect("no statement evicted while the test counted them");
    calls(&statements, SETTINGS_READ)
}

/// A demographic query judges no `EHR_ACCESS` condition, so it reads no
/// access settings, while a clinical query reads them on every request on a
/// replica that holds no copy of them (#6110).
#[tokio::test]
async fn a_demographic_query_reads_no_access_settings() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it (shared_preload_libraries)");
    ehr_with_composition(&app).await;
    let demographic = json!({ "q": "SELECT p/uid/value, p/name/value FROM PERSON p LIMIT 20" });
    assert_eq!(
        settings_reads(&app, &pool, &demographic.to_string(), REQUESTS).await,
        0,
        "a demographic query reads no access settings"
    );
    let clinical = settings_reads(&app, &pool, &population(""), REQUESTS).await;
    assert!(
        clinical >= REQUESTS,
        "a clinical query reads the settings it is judged by: {clinical} reads"
    );
}
