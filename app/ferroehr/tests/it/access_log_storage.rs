// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The bytes an access-log entry takes on disk, measured on a seeded log
//! against a real `PostgreSQL` 18 (shared testkit harness, #5784).
//!
//! A deployment writes one entry per access, so the size of an entry decides
//! how far the log grows. The seed is EHR reads through the audit drain, as
//! the REST layer records them: many EHRs, a few users, varied addresses,
//! a few accesses per request. No openEHR spec governs audit storage: our
//! own design.

use std::sync::Arc;

use sqlx::Connection as _;
use std::time::Duration;

use ferroehr::access_log::checkpoint::Checkpoints;
use ferroehr::access_log::search::LogQuery;
use ferroehr::db::domain::DomainPools;
use ferroehr::system_log::event::{AuditEvent, EventActionCode, EventOutcome, ObjectClass};
use ferroehr::system_log::sender::{
    AuditHandle, AuditSender, ResolvedSubject, SubjectLookup, SubjectResolver, start,
};
use ferroehr::system_log::store::{AuditCriterion, AuditSearchFilter, AuditStore};
use ferroehr::versioning::signature::trust::TrustedCertificates;
use openehr_base::containers::NonEmptyVec;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;

/// The system the log records as.
const SYSTEM: &str = "cdr.example.org";

/// The entries the seed writes.
const ENTRIES: u32 = 10_000;

/// The EHRs the seed reads.
const EHRS: u32 = 500;

/// The users who read them.
const USERS: u32 = 50;

/// The accesses one request records.
const PER_REQUEST: u32 = 8;

/// The ceiling on the bytes an entry takes in every relation of the access
/// log, heap and indexes (#5784).
const CEILING: i64 = 1_653;

/// The EHR id of EHR `n`.
fn ehr(n: u32) -> String {
    format!("7d44b88c-4199-4bad-97dc-{n:012x}")
}

/// A resolver that names the subject of every EHR.
fn subjects() -> SubjectResolver {
    Arc::new(|ehr_id: String| {
        Box::pin(async move {
            SubjectLookup::Found(ResolvedSubject {
                id: format!("patient-{}", ehr_id.get(24..).unwrap_or_default()),
                namespace: Some("nl.example.patients".to_owned()),
            })
        })
    })
}

/// Read `n` of the seed.
fn read(n: u32) -> AuditEvent {
    let mut event = AuditEvent::new(
        EventActionCode::Read,
        ObjectClass::Ehr,
        EventOutcome::Success,
    );
    event.user_id = format!("user-{}", n % USERS);
    event.client_ip = Some(format!("10.0.{}.{}", n % 7, n % 251));
    event.ehr_id = Some(ehr((n * 7919) % EHRS));
    event
}

/// The relations an entry takes room in: its row and its search indexes, its
/// shared part, its search tokens and their sets, and the seals of its
/// windows.
const RELATIONS: [&str; 5] = [
    "access_log_entry",
    "access_log_shared",
    "audit_search_token",
    "audit_search_set",
    "access_log_seal",
];

/// Each relation of [`RELATIONS`] with the bytes its heap and its indexes
/// take.
async fn sizes(pool: &sqlx::PgPool) -> Vec<(String, i64, i64)> {
    sqlx::query_as(
        "SELECT c.relname::text, pg_table_size(c.oid), pg_indexes_size(c.oid) FROM pg_class c \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = 'audit' AND c.relkind = 'r' AND c.relname = ANY ($1) \
         ORDER BY c.relname",
    )
    .bind(RELATIONS)
    .fetch_all(pool)
    .await
    .expect("the sizes are read")
}

/// A log seeded with `entries` reads, its drain, its checkpoints and its
/// pool, every entry chained.
struct Seeded {
    db: testkit::TestDb,
    drain: Option<AuditHandle>,
    sender: AuditSender,
    checkpoints: Checkpoints,
}

/// Seed a fresh log with the reads `0..entries` and wait for the chainer to
/// link every one.
async fn seed(entries: u32) -> Seeded {
    seed_in(testkit::db().await.expect("testkit database"), entries).await
}

/// [`seed`] in the database `db`.
async fn seed_in(db: testkit::TestDb, entries: u32) -> Seeded {
    let (drain, sender, checkpoints) = seed_on(&db.pool(), entries).await;
    Seeded {
        db,
        drain: Some(drain),
        sender,
        checkpoints,
    }
}

/// Seed the log of `pool` with the reads `0..entries` and wait for the
/// chainer to link every one; returns its drain, its sender and its
/// checkpoints.
async fn seed_on(pool: &sqlx::PgPool, entries: u32) -> (AuditHandle, AuditSender, Checkpoints) {
    let pools = DomainPools::from_shared(pool);
    let config = ferroehr::system_log::config::AuditConfig {
        enabled: true,
        ..ferroehr::system_log::config::AuditConfig::default()
    };
    let (sender, drain) = start(config, Some(subjects()), pools.audit.clone())
        .await
        .expect("the audit drain starts");
    let signer =
        crate::access_log_checkpoint::keyring(&crate::access_log_checkpoint::generate_key());
    let checkpoints = Checkpoints::new(
        pools.audit.clone(),
        SYSTEM.to_owned(),
        signer,
        Arc::new(TrustedCertificates::default()),
    );
    assert!(
        sender.store().use_access_log(checkpoints.store().clone()),
        "the drain appends through the signing store"
    );
    for first in (0..entries).step_by(usize::try_from(PER_REQUEST).expect("a step")) {
        let events = (first..first + PER_REQUEST).map(read).collect();
        sender
            .record(events, None)
            .await
            .expect("the reads are recorded");
    }
    let expected = i64::from(entries);
    let deadline =
        std::time::Instant::now() + Duration::from_secs(120 * u64::from(entries.div_ceil(ENTRIES)));
    loop {
        let chained: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_record")
            .fetch_one(pool)
            .await
            .expect("the access log is counted");
        if chained == expected {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "every read is one entry: {chained} of {expected}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    (drain, sender, checkpoints)
}

/// The log the plan tests read, seeded once per test binary build (#6352):
/// [`ENTRIES`] reads, vacuumed. Each test reads its own clone of it.
async fn plan_log() -> testkit::TestDb {
    testkit::seeded::seeded_db("access_log_storage plan log", async |db| {
        let pool = db.pool();
        let (drain, _sender, _checkpoints) = seed_on(&pool, ENTRIES).await;
        vacuum(&pool).await;
        let runtime = drain.runtime_pool();
        drain.shutdown(Duration::from_secs(10)).await;
        runtime.close().await;
    })
    .await
    .expect("the seeded plan log")
}

/// Vacuum and analyse every relation of [`RELATIONS`], as autovacuum leaves
/// them between its runs.
async fn vacuum(pool: &sqlx::PgPool) {
    for table in RELATIONS {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "VACUUM (ANALYZE) audit.{table}"
        )))
        .execute(pool)
        .await
        .expect("the relation is vacuumed");
    }
}

/// The plan of `count`, a statement counting the ITI-81 index, as JSON text.
async fn plan(pool: &sqlx::PgPool, count: &str) -> String {
    let plan: serde_json::Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "EXPLAIN (FORMAT JSON) {count}"
    )))
    .fetch_one(pool)
    .await
    .expect("the count is planned");
    plan.to_string()
}

/// The ITI-81 total of the access log, the whole log and a date window,
/// reads no entry's row: each is counted from the entries' time index alone,
/// which carries whether an entry is indexed and its key, so the entries a
/// write holds are left out by their key (#5784, #5968, #6242, #7552).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_iti81_total_is_counted_from_the_time_index() {
    let db = plan_log().await;
    let pool = db.pool();
    for count in [
        "SELECT count(*) FROM audit.access_log_search()",
        "SELECT count(*) FROM audit.access_log_search() \
         WHERE recorded_at >= now() - interval '1 hour' AND recorded_at < now()",
    ] {
        let plan = plan(&pool, count).await;
        let nodes = plan_nodes(&serde_json::from_str(&plan).expect("a plan"));
        let entries = || {
            nodes
                .iter()
                .filter(|(_, read, _)| read == "access_log_entry")
        };
        assert!(
            entries().count() > 0
                && entries().all(|(kind, _, index)| kind == "Index Only Scan"
                    && index == "ix_access_log_entry_time"),
            "`{count}` reads no entry's row: {plan}"
        );
    }
}

/// The newest entries of the ITI-81 search, the person's trail and a page of
/// the log are read through the entries' indexes in their order, never by a
/// sort of the whole log (#6319, #7552).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_newest_page_reads_the_index_in_its_order() {
    let db = plan_log().await;
    let pool = db.pool();
    for (page, index) in [
        (
            "SELECT chain_seq FROM audit.access_log_search() ORDER BY recorded_at DESC LIMIT 21",
            "ix_access_log_entry_time",
        ),
        (
            "SELECT chain_seq, content FROM audit.access_log_record \
             ORDER BY time_recorded DESC LIMIT 21",
            "ix_access_log_entry_time",
        ),
        (
            "SELECT chain_seq FROM audit.access_log_search() \
             WHERE patient_id = 'patient-000000000007' ORDER BY recorded_at DESC LIMIT 21",
            "ix_access_log_entry_patient",
        ),
    ] {
        let plan = plan(&pool, page).await;
        let nodes = plan_nodes(&serde_json::from_str(&plan).expect("a plan"));
        // NOTE: our own design (#6373), a filter the planner knows to match a few rows may read
        // them through its index as a bitmap and sort those few.
        assert!(
            nodes.iter().any(|(kind, read, used)| used == index
                && (kind == "Bitmap Index Scan"
                    || (read == "access_log_entry" && kind.starts_with("Index"))))
                && nodes
                    .iter()
                    .all(|(kind, read, _)| read != "access_log_entry" || kind != "Seq Scan"),
            "`{page}` reads {index}, never the whole log: {plan}"
        );
    }
}

/// An ITI-81 page finds its records through the entries' time index once and
/// reads each access-log record it serves by one primary-key read of its row
/// (#6320).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_iti81_page_reads_each_record_it_serves_by_its_key() {
    let db = plan_log().await;
    let pool = db.pool();
    let filter = AuditSearchFilter {
        count: 20,
        ..AuditSearchFilter::default()
    };
    let (sql, values) = ferroehr::system_log::store::search_page::page_statement(&pool, &filter)
        .await
        .expect("the criteria resolve")
        .expect("a page");
    let plan: serde_json::Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("EXPLAIN (ANALYZE, FORMAT JSON) {sql}")),
        values,
    )
    .fetch_one(&pool)
    .await
    .expect("the page is planned and run");
    let mut loops = Vec::new();
    executed(&plan, &mut loops);
    assert!(
        loops
            .iter()
            .filter(|(_, _, index, _)| index == "ix_access_log_entry_time")
            .all(|(.., n)| *n <= 1),
        "the time index is read for the page's keys, never once a record: {plan}"
    );
    assert!(
        loops
            .iter()
            .filter(|(_, read, ..)| read == "access_log_entry")
            .all(|(kind, ..)| kind.starts_with("Index")),
        "an entry's row is read through an index: {plan}"
    );
    assert!(
        loops
            .iter()
            .any(|(_, read, index, n)| read == "access_log_entry"
                && index == "pk_access_log_entry"
                && *n == 20),
        "each of the 20 records served is read by its key once: {plan}"
    );
}

/// Every executed node of `plan` as (type, relation, index, loops).
fn executed(plan: &serde_json::Value, nodes: &mut Vec<(String, String, String, u64)>) {
    match plan {
        serde_json::Value::Array(items) => items.iter().for_each(|item| executed(item, nodes)),
        serde_json::Value::Object(members) => {
            if let Some(kind) = members.get("Node Type").and_then(serde_json::Value::as_str) {
                let text = |name: &str| {
                    members
                        .get(name)
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                let loops = members
                    .get("Actual Loops")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or_default();
                nodes.push((
                    kind.to_owned(),
                    text("Relation Name"),
                    text("Index Name"),
                    loops,
                ));
            }
            members.values().for_each(|value| executed(value, nodes));
        }
        _ => {}
    }
}

/// Every node of the plan `plan`: its type, the relation it reads and the
/// index it reads it by, empty when it names none.
fn plan_nodes(plan: &serde_json::Value) -> Vec<(String, String, String)> {
    let mut nodes = Vec::new();
    let mut pending = vec![plan];
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::Array(items) => pending.extend(items),
            serde_json::Value::Object(members) => {
                if let Some(kind) = members.get("Node Type").and_then(serde_json::Value::as_str) {
                    let text = |name: &str| {
                        members
                            .get(name)
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_owned()
                    };
                    nodes.push((kind.to_owned(), text("Relation Name"), text("Index Name")));
                }
                pending.extend(members.values());
            }
            _ => {}
        }
    }
    nodes
}

/// The seeded log takes no more than [`CEILING`] bytes per entry, every
/// relation of the access log counted, after a vacuum, as the log stands
/// between the autovacuum runs of a deployment.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_entry_takes_no_more_than_its_ceiling_on_disk() {
    let seeded = seed(ENTRIES).await;
    let pool = seeded.db.pool();
    let expected = i64::from(ENTRIES);
    vacuum(&pool).await;
    let sizes = sizes(&pool).await;
    let total: i64 = sizes.iter().map(|(_, heap, indexes)| heap + indexes).sum();
    let per_entry = total.div_euclid(expected);
    let table = sizes
        .iter()
        .map(|(name, heap, indexes)| {
            format!(
                "{name}: {} + {} B/entry (heap + indexes)",
                heap.div_euclid(expected),
                indexes.div_euclid(expected)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    println!("access-log storage over {ENTRIES} entries: {per_entry} B/entry ({table})");
    assert!(
        per_entry <= CEILING,
        "an entry takes {per_entry} bytes, above {CEILING}: {table}"
    );
}

/// The ITI-81 search of `filter`, counted.
async fn found(seeded: &Seeded, criteria: Vec<AuditCriterion>) -> i64 {
    found_in(seeded.sender.store(), criteria).await
}

/// The ITI-81 total of the records `criteria` match in `store`.
async fn found_in(store: &AuditStore, criteria: Vec<AuditCriterion>) -> i64 {
    store
        .search(&AuditSearchFilter {
            criteria,
            count: 1,
            total: true,
            ..AuditSearchFilter::default()
        })
        .await
        .expect("the ITI-81 search answers")
        .total
        .expect("the search counts")
}

/// The reads of the seed `0..entries` that `keep` keeps, counted.
fn reads(entries: u32, keep: impl Fn(&AuditEvent) -> bool) -> i64 {
    i64::try_from((0..entries).map(read).filter(|event| keep(event)).count()).expect("a count")
}

/// On the seeded log the verifier, the ITI-81 search, the reads of one
/// EHR's log and the erasure of an entry answer as the definitions of each
/// say, whatever form the log stores an entry in (#5784).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_seeded_log_verifies_searches_reads_and_erases() {
    const SEEDED: u32 = 400;
    let seeded = seed(SEEDED).await;
    let pool = seeded.db.pool();
    let findings = crate::fixtures::verify_chain(&pool)
        .await
        .expect("the chains are verified");
    assert!(findings.is_empty(), "the seeded log verifies: {findings:?}");

    let patient = "patient-000000000007";
    let of_patient = |event: &AuditEvent| event.ehr_id.as_deref() == Some(&ehr(7));
    assert_eq!(
        found(
            &seeded,
            vec![AuditCriterion::Patient(vec![patient.to_owned()])]
        )
        .await,
        reads(SEEDED, of_patient)
    );
    let of_user = |event: &AuditEvent| event.user_id == "user-3";
    assert_eq!(
        found(
            &seeded,
            vec![AuditCriterion::Agent(vec!["user-3".to_owned()])]
        )
        .await,
        reads(SEEDED, of_user)
    );
    let from_address = |event: &AuditEvent| {
        event
            .client_ip
            .as_deref()
            .is_some_and(|address| address.contains("10.0.2.9"))
    };
    assert_eq!(
        found(
            &seeded,
            vec![AuditCriterion::Address(vec!["10.0.2.9".to_owned()])]
        )
        .await,
        reads(SEEDED, from_address)
    );
    assert_eq!(found(&seeded, Vec::new()).await, i64::from(SEEDED));

    let log = seeded.checkpoints.store();
    let own = log
        .search(&LogQuery {
            ehr_id: Some(ehr(7)),
            ..LogQuery::default()
        })
        .await
        .expect("the EHR's log is read");
    assert_eq!(
        i64::try_from(own.len()).expect("a count"),
        reads(SEEDED, of_patient)
    );
    let Some(AccessLogRecord::AccessLogEntry(erased)) = own.first() else {
        panic!("the EHR's log holds entries: {own:?}");
    };
    let time_removed: DvDateTime = serde_json::from_value(serde_json::json!({
        "_type": "DV_DATE_TIME", "value": "2031-11-08T00:00:00Z"
    }))
    .expect("the time reads");
    let ground: DvCodedText = serde_json::from_value(serde_json::json!({
        "_type": "DV_CODED_TEXT", "value": "erasure",
        "defining_code": { "terminology_id": { "value": "local" }, "code_string": "erased" }
    }))
    .expect("the ground reads");
    log.tombstone(
        erased.uid.value(),
        time_removed,
        NonEmptyVec::new(vec![ground]).expect("one ground"),
    )
    .await
    .expect("the tombstone is written")
    .expect("the entry is there");

    let own_after = log
        .search(&LogQuery {
            ehr_id: Some(ehr(7)),
            ..LogQuery::default()
        })
        .await
        .expect("the EHR's log is read");
    assert_eq!(
        own_after.len() + 1,
        own.len(),
        "the erased entry leaves the EHR's log"
    );
    assert_eq!(
        found(
            &seeded,
            vec![AuditCriterion::Patient(vec![patient.to_owned()])]
        )
        .await,
        reads(SEEDED, of_patient) - 1,
        "the erased entry leaves the ITI-81 search"
    );
    assert_eq!(found(&seeded, Vec::new()).await, i64::from(SEEDED) - 1);
    assert!(
        matches!(
            log.read(erased.uid.value()).await.expect("read"),
            Some(AccessLogRecord::AccessLogTombstone(_))
        ),
        "the entry reads as its tombstone"
    );
    let findings = crate::fixtures::verify_chain(&pool)
        .await
        .expect("the chains are verified");
    assert!(
        findings.is_empty(),
        "the log verifies over the tombstone: {findings:?}"
    );
}

/// The entries the ITI-81 page's scale test seeds (#6373).
const AT_SCALE: u32 = 200_000;

/// On a log of [`AT_SCALE`] entries an ITI-81 page, unfiltered and by a
/// patient, a date window and an address, starts no parallel worker and reads
/// fewer than 1,000 buffers (#6373).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_iti81_page_at_scale_starts_no_worker_and_reads_few_buffers() {
    let seeded = seed(AT_SCALE).await;
    let pool = seeded.db.pool();
    let now = jiff::Timestamp::now();
    let filters = [
        ("unfiltered", Vec::new(), None),
        (
            "patient",
            vec![AuditCriterion::Patient(vec![
                "patient-000000000007".to_owned(),
            ])],
            None,
        ),
        (
            "date",
            Vec::new(),
            Some(now - jiff::SignedDuration::from_secs(3600)),
        ),
        (
            "address",
            vec![AuditCriterion::Address(vec!["10.0.2.9".to_owned()])],
            None,
        ),
    ];
    vacuum(&pool).await;
    {
        for (name, criteria, from) in &filters {
            let filter = AuditSearchFilter {
                count: 20,
                criteria: criteria.clone(),
                from: *from,
                ..AuditSearchFilter::default()
            };
            let (sql, values) =
                ferroehr::system_log::store::search_page::page_statement(&pool, &filter)
                    .await
                    .expect("the criteria resolve")
                    .expect("a page");
            let mut conn = ferroehr::db::acquire::acquire(&pool)
                .await
                .expect("a connection");
            sqlx::query("SET max_parallel_workers_per_gather = 2")
                .execute(&mut *conn)
                .await
                .expect("parallel plans are allowed");
            let mut plan = serde_json::Value::Null;
            for _ in 0..3 {
                plan = sqlx::query_scalar_with(
                    sqlx::AssertSqlSafe(format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {sql}")),
                    values.clone(),
                )
                .fetch_one(&mut *conn)
                .await
                .expect("the page is planned and run");
            }
            let mut nodes = Vec::new();
            executed(&plan, &mut nodes);
            let buffers = ["Shared Hit Blocks", "Shared Read Blocks"]
                .iter()
                .map(|field| plan[0]["Plan"][field].as_u64().unwrap_or_default())
                .sum::<u64>();
            eprintln!(
                "ITI-81 page at {AT_SCALE}, {name}: {buffers} buffers, {} ms",
                plan[0]["Execution Time"]
            );
            assert!(
                nodes.iter().all(|(kind, ..)| !kind.starts_with("Gather")),
                "{name}: the page starts no worker: {plan}"
            );
            assert!(
                buffers < 1_000,
                "{name}: the page reads {buffers} buffers: {plan}"
            );
        }
    }
}

/// The ITI-81 address search of `address`, counted ([`found_in`]).
async fn by_address(store: &AuditStore, address: &str) -> i64 {
    found_in(
        store,
        vec![AuditCriterion::Address(vec![address.to_owned()])],
    )
    .await
}

/// A read from `address`, recorded through the sender as a request records
/// it.
async fn recorded_from(seeded: &Seeded, n: u32, address: &str) {
    let mut event = read(n);
    event.client_ip = Some(address.to_owned());
    seeded
        .sender
        .record(vec![event], None)
        .await
        .expect("the read is recorded");
}

/// A search on a token parameter finds an entry the moment it is written,
/// with no frontier round after it: an entry carries its search tokens from
/// its commit (#7552). Every indexed entry of the log carries them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_token_search_finds_an_entry_written_a_moment_before() {
    let mut seeded = seed(16).await;
    let pool = seeded.db.pool();
    let store = seeded.sender.store().clone();
    seeded
        .drain
        .take()
        .expect("the drain runs")
        .shutdown(Duration::from_secs(10))
        .await;
    recorded_from(&seeded, 7, "10.77.0.1").await;
    assert_eq!(
        by_address(&store, "10.77.0.1").await,
        1,
        "the new entry is found"
    );
    let tokenless: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_log_entry \
          WHERE render_policy_id IS NOT NULL AND coalesce(cardinality(search_tokens), 0) = 0",
    )
    .fetch_one(&pool)
    .await
    .expect("the log is read");
    assert_eq!(
        tokenless, 0,
        "every indexed entry carries its search tokens"
    );
}

/// A transaction another session holds open, which keeps the frontier back,
/// does not hold a token search back: the search answers at once with the
/// entry written after it opened (#7552).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds a transaction open on a raw pool connection, outside any request"
)]
async fn a_token_search_is_not_held_back_by_an_open_transaction() {
    let seeded = seed(16).await;
    let pool = seeded.db.pool();
    let store = seeded.sender.store().clone();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut open = conn.begin().await.expect("begin");
    sqlx::query("SELECT pg_current_xact_id()")
        .execute(&mut *open)
        .await
        .expect("the open transaction takes an xid");
    recorded_from(&seeded, 9, "10.77.0.2").await;
    let found = tokio::time::timeout(Duration::from_secs(5), by_address(&store, "10.77.0.2"))
        .await
        .expect("the search answers while the transaction is open");
    assert_eq!(found, 1, "the entry is found");
    open.rollback().await.expect("the open transaction ends");
}

/// The entries a second the steady-load test writes: 100 requests of
/// [`PER_REQUEST`] reads (#7166).
const STEADY_RATE: u32 = 800;

/// The most buffers an ITI-81 page by its date window may read under the
/// steady load: 86 to 121 on PostgreSQL 18 and 64 to 105 on 19 (#7722).
const PAGE_OWN: u64 = 130;

/// Under a steady write load an ITI-81 page by its date window reads within
/// [`PAGE_OWN`] buffers, whatever the entries the load wrote a moment before
/// (#7166, #7552), reading its render policy and each shared part once
/// (#7722). The test runs on the isolated cluster
/// (`testkit::isolated`), where no other test's transaction holds a snapshot
/// back (#7198).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn under_a_steady_write_load_a_page_stays_bounded() {
    let seeded = seed_in(
        testkit::isolated::db()
            .await
            .expect("an isolated testkit database"),
        ENTRIES,
    )
    .await;
    let pool = seeded.db.pool();
    vacuum(&pool).await;
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writers: Vec<_> = (0..4_u32)
        .map(|writer| {
            let sender = seeded.sender.clone();
            let stop = Arc::clone(&stop);
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs_f64(
                    4.0 * f64::from(PER_REQUEST) / f64::from(STEADY_RATE),
                ));
                let mut n = 100_000 * (writer + 1);
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    tick.tick().await;
                    let events = (n..n + PER_REQUEST).map(read).collect();
                    n += PER_REQUEST;
                    sender
                        .record(events, None)
                        .await
                        .expect("the reads are recorded");
                }
            })
        })
        .collect();
    let filter = AuditSearchFilter {
        count: 20,
        from: Some("2026-01-01T00:00:00Z".parse().expect("an instant")),
        ..AuditSearchFilter::default()
    };
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let first: i64 = sqlx::query_scalar("SELECT max(id) FROM audit.access_log_entry")
        .fetch_one(&pool)
        .await
        .expect("the last entry id reads");
    let mut samples: Vec<u64> = Vec::new();
    for _ in 0..24 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let (sql, values) =
            ferroehr::system_log::store::search_page::page_statement(&pool, &filter)
                .await
                .expect("the criteria resolve")
                .expect("a page");
        let plan: serde_json::Value = sqlx::query_scalar_with(
            sqlx::AssertSqlSafe(format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {sql}")),
            values,
        )
        .fetch_one(&pool)
        .await
        .expect("the page runs");
        samples.push(
            ["Shared Hit Blocks", "Shared Read Blocks"]
                .iter()
                .map(|field| plan[0]["Plan"][field].as_u64().unwrap_or_default())
                .sum::<u64>(),
        );
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for writer in writers {
        writer.await.expect("the writer ends");
    }
    let written: i64 = sqlx::query_scalar("SELECT max(id) FROM audit.access_log_entry")
        .fetch_one(&pool)
        .await
        .expect("the last entry id reads");
    assert!(
        written - first >= i64::from(STEADY_RATE) * 3,
        "the load wrote {} entries in six seconds",
        written - first
    );
    eprintln!("steady load page buffers: {samples:?}");
    assert!(
        samples.iter().all(|read| *read <= PAGE_OWN),
        "a page read more than {PAGE_OWN} buffers: {samples:?}"
    );
}

/// A tombstone holds no search tokens at all, `NULL`, and names no render
/// policy, whether its entry was written a moment or long before (#7552).
/// `'{}'` is left to an entry that names its render policy and rendered no
/// token (#7235).
#[tokio::test]
async fn a_tombstone_holds_no_search_tokens() {
    let seeded = seed(64).await;
    let pool = seeded.db.pool();
    let entries: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, uid::text FROM audit.access_log_entry WHERE time_removed IS NULL \
         ORDER BY id OFFSET 10 LIMIT 2",
    )
    .fetch_all(&pool)
    .await
    .expect("two entries of the log");
    for (id, uid) in &entries {
        tombstone(&seeded, uid).await;
        let (policy, tokens): (Option<i32>, Option<Vec<i32>>) = sqlx::query_as(
            "SELECT render_policy_id, search_tokens FROM audit.access_log_entry WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .expect("the tombstone reads");
        assert_eq!(
            (policy, tokens),
            (None, None),
            "the tombstone of {id} names no policy and holds no tokens"
        );
    }
}

/// Replace the entry `uid` of `seeded` by its tombstone.
async fn tombstone(seeded: &Seeded, uid: &str) {
    let time_removed: DvDateTime = serde_json::from_value(serde_json::json!({
        "_type": "DV_DATE_TIME", "value": "2031-11-08T00:00:00Z"
    }))
    .expect("the time reads");
    let ground: DvCodedText = serde_json::from_value(serde_json::json!({
        "_type": "DV_CODED_TEXT", "value": "erasure",
        "defining_code": { "terminology_id": { "value": "local" }, "code_string": "erased" }
    }))
    .expect("the ground reads");
    seeded
        .checkpoints
        .store()
        .tombstone(
            uid,
            time_removed,
            NonEmptyVec::new(vec![ground]).expect("one ground"),
        )
        .await
        .expect("the tombstone is written")
        .expect("the entry is there");
}
