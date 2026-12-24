// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `LATEST_VERSION` read of an object whose versions share one node tree
//! reads that tree once (#4944), against a real `PostgreSQL` 18.
//!
//! A version whose content equals its predecessor's reads its predecessor's
//! node rows (#4415), so one node row of a long identical-content chain
//! belongs to every version of the chain. The storage bench's `supersede`
//! chains, about 1 200 identical versions each and grown after the seed's
//! `ANALYZE`, made the flat FROM shape join each such row to every version of
//! its chain before the head filter removed all but one (run 41799106844).
//! The fixture rebuilds that state the way the bench builds it: one payload
//! committed over the population, one object per EHR superseded with the
//! same payload, the statistics taken, autovacuum held off so they stay those
//! of the seed, and then two chains. The plan is read with
//! `EXPLAIN (ANALYZE, BUFFERS)` inside a rolled-back transaction
//! (<https://www.postgresql.org/docs/18/sql-explain.html>). No openEHR spec
//! governs storage access paths: our own design.

use std::sync::Arc;

use serde_json::Value;
use sqlx::{Executor as _, PgPool};

use ferroehr::aql::ir::Params;
use ferroehr::aql::lineage::ArchetypeLineage;
use ferroehr::aql::sql::SqlCtx;
use ferroehr::config::profile::SpecProfile;
use ferroehr::service::FerroEhrService;

use crate::fixtures::{ckm_example, create_ehr, db_now, observation_composition, uv};

/// EHRs of the seed.
const SEED_EHRS: usize = 20;
/// Compositions of the seed, spread over its EHRs, all of one payload.
const SEED_COMPOSITIONS: usize = 300;
/// Versions of each identical-content chain: far more than the store holds
/// objects, so a read that reaches a shared row through every version of its
/// chain outgrows the bound.
const CHAIN: u32 = 1_200;

/// The relations whose statistics the chains must not refresh.
const FROZEN: &str = "SELECT format('%I.%I', n.nspname, c.relname) \
     FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE c.relkind = 'r' AND c.relname IN ('version_hot', 'node_hot', 'vo_head', \
                                               'commit_audit_facts', 'commit_audit_shared') \
     ORDER BY 1";

/// The store the reads run over.
struct Seeded {
    /// The objects the store holds, each a row of a `LATEST_VERSION` read.
    objects: u32,
    /// An instant after the seed and before the chains.
    before_chains: jiff::Timestamp,
}

/// The seed, its statistics, and then two chains of [`CHAIN`] identical
/// versions the statistics never see.
async fn seed(svc: &FerroEhrService, pool: &PgPool) -> Seeded {
    let mut ehrs = Vec::new();
    for _ in 0..SEED_EHRS {
        ehrs.push(create_ehr(svc).await);
    }
    let body = observation_composition("bench payload", 120.0);
    for ehr in ehrs.iter().cycle().take(SEED_COMPOSITIONS) {
        svc.create_composition(*ehr, uv(&body, "249", None))
            .await
            .expect("commit a seed composition");
    }
    // The bench's kept objects: superseded once with the same payload, so the
    // statistics already see a shared tree.
    for ehr in &ehrs {
        let first = svc
            .create_composition(*ehr, uv(&body, "249", None))
            .await
            .expect("commit a kept composition");
        let preceding = first.version_uid();
        svc.update_composition(*ehr, first.vo_id, uv(&body, "251", Some(&preceding)))
            .await
            .expect("supersede the kept composition");
    }
    pool.execute("ANALYZE").await.expect("analyze the seed");
    ferroehr::db::parent_statistics::refresh_pools(
        &ferroehr::db::domain::DomainPools::from_shared(pool),
    )
    .await
    .expect("analyze the seeded partitioned parents");
    let frozen: Vec<String> = sqlx::query_scalar(FROZEN)
        .fetch_all(pool)
        .await
        .expect("name the relations the chains grow");
    for relation in frozen {
        pool.execute(sqlx::AssertSqlSafe(format!(
            "ALTER TABLE {relation} SET (autovacuum_enabled = off)"
        )))
        .await
        .expect("hold autovacuum off the relations the chains grow");
    }
    let before_chains = db_now(pool).await;
    let ehr = *ehrs.first().expect("the seed holds EHRs");
    for _ in 0..2 {
        let mut head = svc
            .create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("the chain's first version");
        for _ in 1..CHAIN {
            let preceding = head.version_uid();
            head = svc
                .update_composition(ehr, head.vo_id, uv(&body, "251", Some(&preceding)))
                .await
                .expect("an identical supersession");
        }
    }
    let objects = SEED_COMPOSITIONS + SEED_EHRS + 2;
    Seeded {
        objects: u32::try_from(objects).expect("a small store"),
        before_chains,
    }
}

/// The lowered statement of a population AQL query.
fn lowered(aql: &str) -> ferroehr::aql::sql::PreparedQuery {
    let ast = openehr_query::parser::parse_str(aql).expect("the AQL parses");
    let params = Params::default();
    let ir = ferroehr::aql::plan(&ast, &params, SpecProfile::default()).expect("the AQL plans");
    let ctx = SqlCtx {
        system_id: "fan.out.test".to_owned(),
        ehr_ids: Vec::new(),
        ehr_scope_kind: ferroehr::aql::sql::EhrScopeKind::Named,
        ehr_access: ferroehr::access_eval::condition::AccessCondition::default(),
        limit: Some(50),
        offset: None,
        archetype_lineage: Arc::new(ArchetypeLineage::default()),
        policy_parties: ferroehr::aql::sql::readers::PolicyParties::Served,
        access_settings: ferroehr::aql::sql::readers::EhrAccessReaders::Every,
        own_records: None,
        caseload: None,
        care_relationships: ferroehr::aql::sql::readers::CareRelationships::default(),
        composition_reads: ferroehr::aql::sql::composition_reads::CompositionReads::Every,
    };
    ferroehr::aql::sql::build(&ir, &params, &ctx).expect("the AQL lowers to SQL")
}

/// `EXPLAIN (ANALYZE, BUFFERS)` of `aql` under the server's own planner
/// settings, rolled back. Without `sequential` the sequential scan is
/// put aside, which shows what the next plan costs.
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
pub(crate) async fn explain(pool: &PgPool, aql: &str, sequential: bool) -> Value {
    let prepared = lowered(aql);
    let mut tx = pool.begin().await.expect("begin the explain transaction");
    if !sequential {
        tx.execute("SET LOCAL enable_seqscan = off")
            .await
            .expect("put the sequential scan aside");
    }
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!(
            "EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {}",
            prepared.sql
        )),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the AQL statement");
    tx.rollback().await.expect("roll the explain back");
    plan
}

/// The rows every node of a plan tree returned over all its loops, with the
/// relation it read, outermost first.
fn emitted(node: &Value, out: &mut Vec<(f64, String)>) {
    let rows = node
        .get("Actual Rows")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let loops = node
        .get("Actual Loops")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let relation = node
        .get("Relation Name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let label = format!(
        "{} {relation}",
        node.get("Node Type").and_then(Value::as_str).unwrap_or("?")
    );
    out.push((rows * loops, label));
    for child in node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        emitted(child, out);
    }
}

/// Which relations a read must touch a bounded number of rows of.
#[derive(Debug, Clone, Copy)]
enum Bounded {
    /// The node rows and the version rows: a shape that enters through the
    /// node rows.
    NodesAndVersions,
    /// The node rows: the streaming shape, whose version spine reads every
    /// version of the population before the head join keeps the current one,
    /// as it did before any version shared a tree.
    Nodes,
}

/// Every scan of a relation `bounded` names returns fewer rows than half a
/// chain over the whole read: a node row reaches one version of its object,
/// never every version that shares its tree.
async fn assert_bounded(pool: &PgPool, aql: &str, bounded: Bounded, objects: u32) {
    let plan = explain(pool, aql, true).await;
    let mut nodes = Vec::new();
    emitted(&plan[0]["Plan"], &mut nodes);
    let bound = f64::from(CHAIN) / 2.0;
    let relations: &[&str] = match bounded {
        Bounded::NodesAndVersions => &["node_hot", "version_hot"],
        Bounded::Nodes => &["node_hot"],
    };
    let rendered = nodes
        .iter()
        .map(|(rows, label)| format!("{rows:>9} {label}"))
        .collect::<Vec<_>>()
        .join("\n");
    let unbounded: Vec<&(f64, String)> = nodes
        .iter()
        .filter(|(rows, label)| {
            *rows >= bound && relations.iter().any(|r| label.ends_with(&format!(" {r}")))
        })
        .collect();
    assert!(
        unbounded.is_empty(),
        "#4944: {aql}\nanswers from {objects} objects, and a scan of {relations:?} returned \
         {bound} rows or more:\n{rendered}"
    );
}

/// The leaves of one OBSERVATION, under its repeated EVENT.
const LEAVES: &str = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value";

/// The population read of the OBSERVATION rows of the seed's payload.
const OBSERVATIONS: &str = "FROM EHR e CONTAINS COMPOSITION c \
     CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.minimal.v1]";

#[tokio::test]
async fn a_latest_read_of_a_shared_tree_reads_it_once() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;
    let reads = [
        // The bench's `flat_2_sibling_leaves` and `flat_3_sibling_leaves`:
        // the flat FROM shape (`ORDER BY`).
        (
            format!(
                "SELECT {LEAVES}/magnitude, {LEAVES}/units {OBSERVATIONS} \
                 ORDER BY c/uid/value LIMIT 50"
            ),
            Bounded::NodesAndVersions,
        ),
        (
            format!(
                "SELECT {LEAVES}/magnitude, {LEAVES}/units, {LEAVES}/precision {OBSERVATIONS} \
                 ORDER BY c/uid/value LIMIT 50"
            ),
            Bounded::NodesAndVersions,
        ),
        // A leaf condition in the flat shape, and a value anchor in both.
        (
            format!(
                "SELECT c/uid/value {OBSERVATIONS} WHERE {LEAVES}/magnitude > 1 \
                 ORDER BY c/uid/value LIMIT 50"
            ),
            Bounded::NodesAndVersions,
        ),
        (
            format!(
                "SELECT c/uid/value {OBSERVATIONS} WHERE {LEAVES}/units = 'mm[Hg]' \
                 ORDER BY c/uid/value LIMIT 50"
            ),
            Bounded::NodesAndVersions,
        ),
        (
            format!("SELECT c/uid/value {OBSERVATIONS} WHERE {LEAVES}/units = 'mm[Hg]' LIMIT 50"),
            Bounded::NodesAndVersions,
        ),
        // The bench's `streaming_*` paths: the LIMIT-streaming shape.
        (
            format!("SELECT {LEAVES}/magnitude, {LEAVES}/units {OBSERVATIONS} LIMIT 50"),
            Bounded::Nodes,
        ),
    ];
    for (aql, bounded) in &reads {
        assert_bounded(&pool, aql, *bounded, seeded.objects).await;
    }
}

/// The bench's `aql_version_at_time`: every version committed at or before
/// an instant before the chains, which no version of a chain is.
///
/// It holds under the seed's statistics and once the audits alone are analysed
/// after the chains, as autovacuum may leave a growing store: the planner then
/// knows that few of them qualify (#8292).
#[tokio::test]
async fn a_read_at_an_instant_reads_a_shared_tree_once() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;
    let aql = format!(
        "SELECT c/uid/value FROM EHR e CONTAINS VERSION \
         v[commit_audit/time_committed <= '{}'] CONTAINS COMPOSITION c LIMIT 50",
        seeded.before_chains
    );
    assert_bounded(&pool, &aql, Bounded::NodesAndVersions, seeded.objects).await;
    for relation in ["commit_audit_facts", "commit_audit_shared"] {
        pool.execute(sqlx::AssertSqlSafe(format!("ANALYZE {relation}")))
            .await
            .expect("analyze the audits alone");
    }
    assert_bounded(&pool, &aql, Bounded::NodesAndVersions, seeded.objects).await;
}

/// Versions of the grown store, each the one version of its object.
const GROWN: u32 = 200_000;

/// Copies the rows of `table` that `of` selects `copies` times, with the values
/// `with` in place of those columns, `i` counting the copies.
pub(crate) async fn grow(
    pool: &PgPool,
    (table, copies): (&str, u32),
    of: &str,
    with: &[(&str, &str)],
) {
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT attname::text FROM pg_attribute \
         WHERE attrelid = $1::regclass AND attnum > 0 AND NOT attisdropped AND attgenerated = '' \
         ORDER BY attnum",
    )
    .bind(table)
    .fetch_all(pool)
    .await
    .expect("the columns of the table");
    let values: Vec<String> = columns
        .iter()
        .map(|column| {
            with.iter()
                .find(|(name, _)| name == column)
                .map_or_else(|| format!("b.{column}"), |(_, value)| (*value).to_owned())
        })
        .collect();
    let sql = format!(
        "INSERT INTO {table} ({}) SELECT {} FROM {table} b CROSS JOIN generate_series(1, {copies}) i \
         WHERE {of} ORDER BY i",
        columns.join(", "),
        values.join(", ")
    );
    pool.execute(sqlx::AssertSqlSafe(sql))
        .await
        .expect("grow the table");
}

/// The rows of the version table a plan read, those its filters dropped
/// included.
fn versions_read(node: &Value) -> f64 {
    let number = |member: &str| node.get(member).and_then(Value::as_f64).unwrap_or(0.0);
    let own = if node.get("Relation Name").and_then(Value::as_str) == Some("version_hot") {
        (number("Actual Rows")
            + number("Rows Removed by Filter")
            + number("Rows Removed by Index Recheck"))
            * number("Actual Loops")
    } else {
        0.0
    };
    own + node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(versions_read)
        .sum::<f64>()
}

/// A store of [`GROWN`] versions, one a minute up to now, with its statistics.
async fn grown_store(pool: &PgPool) {
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(pool));
    let ehr = create_ehr(&svc).await;
    let first = svc
        .create_composition(
            ehr,
            uv(&observation_composition("grown", 120.0), "249", None),
        )
        .await
        .expect("commit the copied composition");
    let vo = "('00000000-0000-4000-8000-' || lpad(to_hex(i), 12, '0'))::uuid";
    let audit = "('00000000-0000-4000-9000-' || lpad(to_hex(i), 12, '0'))::uuid";
    let at = format!("now() - ({GROWN} - i) * interval '1 minute'");
    let object = format!("b.vo_id = '{}'", first.vo_id);
    let audited = format!("b.id = (SELECT commit_audit_id FROM version b WHERE {object})");
    grow(
        pool,
        ("commit_audit_facts", GROWN),
        &audited,
        &[("id", audit), ("time_committed", &at)],
    )
    .await;
    grow(
        pool,
        ("version", GROWN),
        &object,
        &[
            ("vo_id", vo),
            ("commit_audit_id", audit),
            ("committed_at", &at),
        ],
    )
    .await;
    grow(
        pool,
        ("vo_head", GROWN),
        &object,
        &[("vo_id", vo), ("committed_at", &at)],
    )
    .await;
    grow(
        pool,
        ("node", GROWN),
        &format!("{object} AND b.num = 0"),
        &[("vo_id", vo)],
    )
    .await;
    for table in ["commit_audit_facts", "version", "vo_head", "node"] {
        pool.execute(sqlx::AssertSqlSafe(format!("VACUUM (ANALYZE) {table}")))
            .await
            .expect("take the statistics of the grown store");
    }
}

/// A read of 50 versions on their commit time stops long before it has read
/// a store of some size, wherever the instant lies (#8292).
///
/// The store holds one version a minute. The versions up to an early instant,
/// a middle one and now are met from its oldest block on, and the newest ones
/// through the block ranges of the commit time.
#[tokio::test]
async fn a_read_on_the_commit_time_does_not_read_the_store() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    grown_store(&pool).await;

    let now = db_now(&pool).await;
    let ago = |minutes: u32| now - jiff::SignedDuration::from_mins(i64::from(minutes));
    for (what, op, instant) in [
        ("an early instant", "<=", ago(GROWN - 100)),
        ("a middle instant", "<=", ago(GROWN.div_euclid(2))),
        ("now", "<=", now),
        ("the newest", ">=", ago(100)),
    ] {
        let aql = format!(
            "SELECT c/uid/value FROM EHR e CONTAINS VERSION \
             v[commit_audit/time_committed {op} '{instant}'] CONTAINS COMPOSITION c LIMIT 50"
        );
        let plan = explain(&pool, &aql, true).await;
        let read = versions_read(&plan[0]["Plan"]);
        let mut nodes = Vec::new();
        emitted(&plan[0]["Plan"], &mut nodes);
        let rendered = nodes
            .iter()
            .map(|(rows, label)| format!("{rows:>9} {label}"))
            .collect::<Vec<_>>()
            .join("\n");
        println!(
            "{what}: {read} of {GROWN} versions read in {} ms",
            plan[0]["Execution Time"]
        );
        assert!(
            read < f64::from(GROWN) / 10.0,
            "{what}: {read} of {GROWN} versions read:\n{rendered}"
        );
    }

    // Measured, not bounded: what a client asks that takes the versions since an
    // instant, under the plan the server picks and without a sequential scan.
    let since = format!(
        "SELECT c/uid/value FROM EHR e CONTAINS VERSION \
         v[commit_audit/time_committed >= '{}'] CONTAINS COMPOSITION c LIMIT 50",
        ago(GROWN.div_euclid(2))
    );
    for sequential in [true, false] {
        let plan = explain(&pool, &since, sequential).await;
        let mut nodes = Vec::new();
        emitted(&plan[0]["Plan"], &mut nodes);
        let labels: Vec<&str> = nodes.iter().map(|(_, label)| label.as_str()).collect();
        println!(
            "since a middle instant, sequential scan {sequential}: {} of {GROWN} versions read \
             in {} ms, estimated cost {}: {labels:?}",
            versions_read(&plan[0]["Plan"]),
            plan[0]["Execution Time"],
            plan[0]["Plan"]["Total Cost"]
        );
    }
}

/// First versions the bench's `create_first_version` commits into one EHR
/// before its paths group reads, scaled down from about 1 950.
const FIRST_VERSIONS: usize = 800;
/// Versions of each of the bench's two `supersede` chains, scaled down from
/// about 1 100.
const BENCH_CHAIN: u32 = 400;
/// The bench's `LIMIT`; an early stop reads a few times this many rows.
const PAGE: f64 = 50.0;

/// The storage bench's store when its paths group runs: the two vendored CKM
/// templates committed in turn over every EHR, one kept object per EHR
/// superseded identically, the seed's statistics, then the commit group's
/// first versions and identical chains in one EHR, and the statistics
/// autovacuum takes of them. Returns the objects the store holds.
async fn seed_bench(svc: &FerroEhrService, pool: &PgPool) -> usize {
    let vital_signs = ckm_example(svc, "vital-signs").await;
    let gp_data_set = ckm_example(svc, "gp-data-set").await;
    let mut ehrs = Vec::new();
    for _ in 0..SEED_EHRS {
        ehrs.push(create_ehr(svc).await);
    }
    for (index, ehr) in ehrs.iter().cycle().take(SEED_COMPOSITIONS).enumerate() {
        let body = if index.div_euclid(SEED_EHRS).is_multiple_of(2) {
            &vital_signs
        } else {
            &gp_data_set
        };
        svc.create_composition(*ehr, uv(body, "249", None))
            .await
            .expect("commit a seed composition");
    }
    for ehr in &ehrs {
        let first = svc
            .create_composition(*ehr, uv(&vital_signs, "249", None))
            .await
            .expect("commit a kept composition");
        let preceding = first.version_uid();
        svc.update_composition(*ehr, first.vo_id, uv(&vital_signs, "251", Some(&preceding)))
            .await
            .expect("supersede the kept composition");
    }
    pool.execute("ANALYZE").await.expect("analyze the seed");
    ferroehr::db::parent_statistics::refresh_pools(
        &ferroehr::db::domain::DomainPools::from_shared(pool),
    )
    .await
    .expect("analyze the seeded partitioned parents");
    let ehr = *ehrs.first().expect("the seed holds EHRs");
    for _ in 0..FIRST_VERSIONS {
        svc.create_composition(ehr, uv(&vital_signs, "249", None))
            .await
            .expect("commit a first version");
    }
    for _ in 0..2 {
        let mut head = svc
            .create_composition(ehr, uv(&vital_signs, "249", None))
            .await
            .expect("the chain's first version");
        for _ in 1..BENCH_CHAIN {
            head = svc
                .update_composition(ehr, head.vo_id, uv(&vital_signs, "251", None))
                .await
                .expect("an identical supersession");
        }
    }
    pool.execute("ANALYZE")
        .await
        .expect("analyze the grown store");
    SEED_COMPOSITIONS + SEED_EHRS + FIRST_VERSIONS + 2
}

/// The bench's `flat_2_sibling_leaves` and `flat_3_sibling_leaves` keep the
/// `LIMIT` early stop: the version rows walked in uid order until 50
/// blood-pressure observations are found (#4944).
#[tokio::test]
async fn a_flat_population_read_stops_at_its_limit() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let objects = seed_bench(&svc, &pool).await;
    let event = "o/data[at0001]/events[at0006]/data[at0003]";
    for leaves in [
        ["at0004", "at0005"].as_slice(),
        &["at0004", "at0005", "at1006"],
    ] {
        let columns: Vec<String> = leaves
            .iter()
            .map(|leaf| format!("{event}/items[{leaf}]/value/magnitude"))
            .collect();
        let aql = format!(
            "SELECT {} FROM EHR e CONTAINS COMPOSITION c \
             CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] \
             ORDER BY c/uid/value LIMIT 50",
            columns.join(", ")
        );
        let plan = explain(&pool, &aql, true).await;
        let mut nodes = Vec::new();
        emitted(&plan[0]["Plan"], &mut nodes);
        let rendered = nodes
            .iter()
            .map(|(rows, label)| format!("{rows:>9} {label}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            nodes.iter().all(|(rows, _)| *rows < 5.0 * PAGE),
            "#4944: {aql}\nover {objects} objects, a node returned {} rows or more, \
             so the read gave up its early stop:\n{rendered}",
            5.0 * PAGE
        );
    }
}

/// The migrations of 6.0.0-rc16 over a store of some size: how long each holds
/// its locks is printed, and none is bounded (#8292).
///
/// `clinical/0020` runs as on a store that has the index it replaces, with a
/// tenth of the audits holding a committer of their own. The two that give a
/// version the time of its audit run over a hundredth that differs, as imports
/// left them, and leave none.
#[tokio::test]
async fn the_migrations_of_the_grown_store_are_timed() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    grown_store(&pool).await;
    sqlx::raw_sql(
        "DROP INDEX idx_commit_audit_shared, idx_commit_audit_time_brin, \
                    idx_commit_audit_shared_committer, idx_commit_audit_committer; \
         CREATE INDEX idx_commit_audit_time_committed ON commit_audit_facts (time_committed); \
         UPDATE commit_audit_facts SET committer = jsonb_build_object( \
             '_type', 'PARTY_IDENTIFIED', 'external_ref', jsonb_build_object( \
                 'id', jsonb_build_object('value', id::text))) \
          WHERE get_byte(uuid_send(id), 15) % 10 = 0;",
    )
    .execute(&pool)
    .await
    .expect("the store as the earlier release left it");
    pool.execute("VACUUM (ANALYZE) commit_audit_facts")
        .await
        .expect("take the statistics of the audits");
    timed(
        &pool,
        "clinical/0020",
        include_str!("../../migrations/clinical/0020_commit_audit_committer_index.sql"),
    )
    .await;

    for (name, script) in [
        (
            "clinical/0021",
            include_str!("../../migrations/clinical/0021_version_time_of_its_audit.sql"),
        ),
        (
            "party/0025, over the same rows",
            include_str!("../../migrations/party/0025_version_time_of_its_audit.sql"),
        ),
    ] {
        sqlx::raw_sql(
            "UPDATE version SET committed_at = committed_at + interval '1 microsecond' \
              WHERE get_byte(uuid_send(vo_id), 15) % 100 = 0; \
             UPDATE vo_head SET committed_at = committed_at + interval '1 microsecond' \
              WHERE get_byte(uuid_send(vo_id), 15) % 100 = 0;",
        )
        .execute(&pool)
        .await
        .expect("versions as an import left them");
        assert!(off_their_audit(&pool).await > 0, "{name}: some differ");
        timed(&pool, name, script).await;
        assert_eq!(off_their_audit(&pool).await, 0, "{name}: none differs");
    }
}

/// Runs `script`, the migration `name`, in one transaction, as the server
/// does, and prints how long it took.
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn timed(pool: &PgPool, name: &str, script: &'static str) {
    let mut tx = pool.begin().await.expect("begin the migration");
    let started = std::time::Instant::now();
    sqlx::raw_sql(script)
        .execute(&mut *tx)
        .await
        .expect("the migration runs");
    tx.commit().await.expect("the migration commits");
    println!("{name}: {:?} over {GROWN} versions", started.elapsed());
}

/// How many versions and head rows have another time than the audit of the
/// version.
async fn off_their_audit(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM version v \
                   JOIN commit_audit_facts a ON a.id = v.commit_audit_id \
                  WHERE v.committed_at <> a.time_committed) \
              + (SELECT count(*) FROM vo_head h \
                   JOIN version v ON v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version \
                  WHERE v.committed_at <> h.committed_at)",
    )
    .fetch_one(pool)
    .await
    .expect("compare the times")
}
