// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access path of every hot path of the storage, pinned as a plan shape.
//!
//! Each hypothesis of the storage performance model claims a specific access
//! path: a primary-key probe on `vo_head` for "what is current", a descending
//! commit-time probe for `version_at_time`, one pruned partition for AQL over
//! the hot tier, a BRIN bitmap scan for a commit-time range, two partition
//! probes for a point read on the partitioned parent. None of those claims
//! needs a clock to check: `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` names the
//! node type, the index and the relation a statement actually touched, and the
//! `PostgreSQL` documentation gives the instrument its own shape — "if you
//! wish to analyze a data-modifying query without changing your tables, you can
//! roll the command back afterwards ... use it inside a transaction and roll
//! back afterwards" (<https://www.postgresql.org/docs/19/sql-explain.html>).
//! Every statement below therefore runs inside a transaction that is rolled
//! back.
//!
//! Sequential scans are discouraged for the duration of each explain
//! transaction. The seeded corpus is a few hundred rows, where a sequential
//! scan is genuinely the cheaper plan and the planner is right to choose it, so
//! a cost-based choice at this scale would pin nothing about a production
//! store; what these tests pin is the access path each statement HAS. Turning
//! the setting off "discourages the planner from using [a sequential scan] if
//! there are other methods available" and cannot suppress one entirely
//! (<https://www.postgresql.org/docs/19/runtime-config-query.html>), so an
//! index that disappears, or a predicate rewritten so no index can serve it,
//! still surfaces here as a `Seq Scan` and fails the assertion.
//!
//! No openEHR spec governs storage mechanics, index choice or partitioning —
//! our own design/extension.

use ferroehr::service::version_update::WriteRequest;
use std::sync::Arc;

use serde_json::{Value, json};
use sqlx::{Executor as _, PgPool, Postgres, Row as _, Transaction};

use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::aql::lineage::ArchetypeLineage;
use ferroehr::aql::sql::SqlCtx;
use ferroehr::config::profile::SpecProfile;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::storage::version_repo::{judged, meta, read};

use crate::fixtures::{ckm_example, composition, uv};

// ── the seeded store ─────────────────────────────────────────────────────────

/// The repository every test in this module explains statements against.
struct Seeded {
    /// The EHR whose content stays in the hot tier.
    ehr: EhrId,
    /// A COMPOSITION container of [`Seeded::ehr`] carrying three versions, so a
    /// revision history and a time-travel read both have a tree to walk.
    vo: VoId,
    /// The storage ordinal of that container's current version.
    sys_version: i32,
    /// The instant the container's first version was committed.
    first_committed: jiff::Timestamp,
}

/// A repository with content in both tiers: several EHRs of live content, and
/// one EHR archived so the `cold` partitions are populated rather than empty.
async fn seed(svc: &FerroEhrService, pool: &PgPool) -> Seeded {
    seed_with_history(svc, pool, 2).await
}

/// [`seed`] with `supersessions` superseding versions on each composition.
async fn seed_with_history(svc: &FerroEhrService, pool: &PgPool, supersessions: u32) -> Seeded {
    let mut first: Option<Seeded> = None;
    for index in 0..8 {
        let ehr = crate::fixtures::create_ehr(svc).await;
        let body = composition(&format!("plan shapes {index}"));
        let created = svc
            .create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("commit the first version");
        let mut latest = created.version_uid();
        let mut committed = created;
        // Each supersession carries content of its own, so every version
        // holds its own node rows: content equal to the preceding tip's would
        // share that tip's rows (#4415) and leave the seed one tree per object.
        for supersession in 1..=supersessions {
            let body = composition(&format!("plan shapes {index} supersession {supersession}"));
            committed = svc
                .update_composition(ehr, committed.vo_id, uv(&body, "251", Some(&latest)))
                .await
                .expect("commit a superseding version");
            latest = committed.version_uid();
        }
        if first.is_none() {
            first = Some(Seeded {
                ehr,
                vo: committed.vo_id,
                sys_version: committed.sys_version,
                first_committed: committed.time_committed,
            });
        }
    }
    // One more EHR, archived: its version, node and attestation rows move into
    // the `cold` partitions, which is what gives a pruning assertion something
    // to exclude.
    let archived = crate::fixtures::create_ehr(svc).await;
    svc.create_composition(archived, uv(&composition("archived"), "249", None))
        .await
        .expect("commit into the EHR that is about to be archived");
    svc.archive_ehrs(&[archived])
        .await
        .expect("archive an EHR into the cold tier");
    for relation in ["version", "node"] {
        let cold: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {relation} WHERE tier = 'cold'"
        )))
        .fetch_one(pool)
        .await
        .expect("count the archived rows");
        assert!(
            cold > 0,
            "the archive populated the cold {relation} partition, so a pruning \
             assertion excludes rows that exist"
        );
    }
    pool.execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seeded corpus");
    first.expect("the seed committed at least one container")
}

// ── the instrument ───────────────────────────────────────────────────────────

/// The `EXPLAIN` prefix every statement below is run under.
pub(crate) const EXPLAIN: &str = "EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) ";

/// Open the transaction an explain runs in: sequential scans discouraged, and
/// rolled back by the caller so `ANALYZE` leaves nothing behind (`PostgreSQL`
/// docs, <https://www.postgresql.org/docs/19/sql-explain.html>).
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
pub(crate) async fn explain_tx(pool: &PgPool) -> Transaction<'static, Postgres> {
    let mut tx = pool.begin().await.expect("begin the explain transaction");
    tx.execute("SET LOCAL enable_seqscan = off")
        .await
        .expect("discourage sequential scans for this transaction");
    tx
}

/// One scan node of a plan tree: what it read, how, and how many rows came out.
#[derive(Debug)]
pub(crate) struct Scan {
    /// The plan node type verbatim (`Index Scan`, `Bitmap Heap Scan`, …).
    pub(crate) node_type: String,
    /// The relation the node read — a partition name where the relation is
    /// partitioned.
    pub(crate) relation: String,
    /// The index the node used, where it used one.
    pub(crate) index: Option<String>,
    /// The condition the node bound that index with, where it used one.
    pub(crate) index_cond: Option<String>,
    /// Rows the node returned, averaged over its loops — `PostgreSQL` 19
    /// reports this as a fraction rather than an integer
    /// (<https://www.postgresql.org/docs/19/sql-explain.html>).
    pub(crate) rows: f64,
    /// Rows the node read and dropped by its filter or its recheck, averaged
    /// over its loops.
    pub(crate) dropped: f64,
    /// Whether the executor ever ran the node. A pruned partition does not
    /// appear in the plan at all; a node that appears but never ran was left
    /// unexecuted at run time, which is a different fact.
    executed: bool,
    /// Shared buffers hit by the node over all its loops, and the loops: the
    /// quotient is the cost of one probe, which no machine load can move.
    shared_hit_blocks: f64,
    pub(crate) loops: f64,
}

impl Scan {
    /// Shared buffers one execution of the node touched.
    fn blocks_per_loop(&self) -> f64 {
        self.shared_hit_blocks / self.loops.max(1.0)
    }
}

/// Every relation-reading node of a plan tree, outermost first.
pub(crate) fn scans(plan: &Value) -> Vec<Scan> {
    fn walk(node: &Value, out: &mut Vec<Scan>) {
        if let Some(relation) = node.get("Relation Name").and_then(Value::as_str) {
            out.push(Scan {
                node_type: node
                    .get("Node Type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                relation: relation.to_owned(),
                index: node
                    .get("Index Name")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                index_cond: node
                    .get("Index Cond")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                rows: node
                    .get("Actual Rows")
                    .and_then(Value::as_f64)
                    .unwrap_or_default(),
                dropped: ["Rows Removed by Filter", "Rows Removed by Index Recheck"]
                    .iter()
                    .filter_map(|member| node.get(member).and_then(Value::as_f64))
                    .sum(),
                executed: node
                    .get("Actual Loops")
                    .and_then(Value::as_i64)
                    .is_some_and(|loops| loops > 0),
                shared_hit_blocks: node
                    .get("Shared Hit Blocks")
                    .and_then(Value::as_f64)
                    .unwrap_or_default(),
                loops: node
                    .get("Actual Loops")
                    .and_then(Value::as_f64)
                    .unwrap_or_default(),
            });
        }
        // An index name can also sit on a Bitmap Index Scan, whose own node
        // carries no relation name; it is reported under its heap parent.
        if let (None, Some(index)) = (
            node.get("Relation Name"),
            node.get("Index Name").and_then(Value::as_str),
        ) && let Some(last) = out.last_mut()
            && last.index.is_none()
        {
            last.index = Some(index.to_owned());
            last.index_cond = node
                .get("Index Cond")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
        }
        for child in node
            .get("Plans")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    let root = plan
        .get(0)
        .and_then(|first| first.get("Plan"))
        .expect("EXPLAIN FORMAT JSON returns a one-element array carrying a Plan");
    walk(root, &mut out);
    out
}

/// A one-line-per-scan rendering, so a failed assertion says what the planner
/// did instead of only what it should have done.
pub(crate) fn render(scans: &[Scan]) -> String {
    scans
        .iter()
        .map(|scan| {
            format!(
                "  {} on {} via {}{} → {} rows, {} dropped, over {} loops{}",
                scan.node_type,
                scan.relation,
                scan.index.as_deref().unwrap_or("(no index)"),
                scan.index_cond
                    .as_deref()
                    .map_or_default(|cond| format!(" {cond}")),
                scan.rows,
                scan.dropped,
                scan.loops,
                if scan.executed {
                    ""
                } else {
                    " (never executed)"
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The scans of `relation`, which for a partitioned relation is the set of
/// partitions the plan did not prune.
pub(crate) fn on<'a>(scans: &'a [Scan], relation: &str) -> Vec<&'a Scan> {
    scans
        .iter()
        .filter(|scan| scan.relation == relation)
        .collect()
}

/// The distinct partitions of `relation` a plan read, in name order.
fn partitions<'a>(scans: &'a [Scan], relation: &str) -> Vec<&'a str> {
    let mut names: Vec<&str> = scans
        .iter()
        .map(|scan| scan.relation.as_str())
        .filter(|name| name.starts_with(relation))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Assert that no plan node carries a row-security qualifier.
fn assert_no_policy_qual(plan: &Value, scans: &[Scan]) {
    let text = plan.to_string();
    for token in ["tenant", "current_setting"] {
        assert!(
            !text.contains(token),
            "H9: no row-security qual reaches a hot path's plan, and none of \
             them reads a session setting ({token}):\n{}",
            render(scans)
        );
    }
}

// ── the hot paths ────────────────────────────────────────────────────────────

#[tokio::test]
async fn the_current_version_read_probes_the_head_row_by_primary_key() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;

    let mut tx = explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}{}",
        read::READ_CURRENT_SQL
    )))
    .bind(seeded.vo)
    .fetch_one(&mut *tx)
    .await
    .expect("explain the current-version read");
    tx.rollback().await.expect("roll the explain back");

    let scans = scans(&plan);
    // H3: "what is current" is one primary-key probe on the head row.
    let head = on(&scans, "vo_head");
    assert_eq!(head.len(), 1, "one vo_head probe:\n{}", render(&scans));
    assert_eq!(
        head[0].index.as_deref(),
        Some("pk_vo_head"),
        "H3: the head row is reached by its primary key:\n{}",
        render(&scans)
    );
    assert_eq!(
        head[0].node_type,
        "Index Scan",
        "H3: the head probe is an index scan:\n{}",
        render(&scans)
    );
    // H3: the version row is reached by an index too, never by a scan of the
    // partition.
    let hot = on(&scans, "version_hot");
    assert_eq!(hot.len(), 1, "one version_hot probe:\n{}", render(&scans));
    assert!(
        hot[0].index.is_some() && hot[0].node_type != "Seq Scan",
        "H3: the version row is reached by an index:\n{}",
        render(&scans)
    );
    assert_no_policy_qual(&plan, &scans);
}

/// A read that selects the policy and definition revisions beside the access
/// revision (`access_revision!`) reads each revision's table once (#7740).
#[tokio::test]
async fn a_read_reads_each_request_revision_once() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;

    let mut tx = explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}{}",
        read::READ_CURRENT_SQL
    )))
    .bind(seeded.vo)
    .fetch_one(&mut *tx)
    .await
    .expect("explain the current-version read");
    tx.rollback().await.expect("roll the explain back");

    let scans = scans(&plan);
    for relation in ["policy_revision", "definition_revision"] {
        let read = on(&scans, relation);
        assert_eq!(read.len(), 1, "one {relation} read:\n{}", render(&scans));
        assert!(
            read[0].loops <= 1.0,
            "{relation} is read once:\n{}",
            render(&scans)
        );
    }
}

/// A COMPOSITION read that judges its own row (#5773) reads the head facts
/// and the version in one statement, every relation of it by an index: the
/// head row by its primary key, the version and the root nodes by theirs.
#[tokio::test]
async fn the_judged_read_reaches_every_row_by_an_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;

    let mut tx = explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}{}",
        judged::JUDGED_CURRENT_SQL
    )))
    .bind(seeded.vo)
    .fetch_one(&mut *tx)
    .await
    .expect("explain the judged current-version read");
    tx.rollback().await.expect("roll the explain back");

    let scans = scans(&plan);
    let head = on(&scans, "vo_head");
    assert!(
        !head.is_empty()
            && head
                .iter()
                .all(|scan| scan.index.as_deref() == Some("pk_vo_head")),
        "the head row is reached by its primary key:\n{}",
        render(&scans)
    );
    let unindexed: Vec<&Scan> = scans
        .iter()
        .filter(|scan| scan.executed && (scan.index.is_none() || scan.node_type == "Seq Scan"))
        .collect();
    assert!(
        unindexed.is_empty(),
        "every row the judged read reads is reached by an index:\n{}",
        render(&scans)
    );
    assert_no_policy_qual(&plan, &scans);
}

#[tokio::test]
async fn version_at_time_probes_the_descending_commit_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;

    let mut tx = explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}{}",
        read::VERSION_AT_SQL
    )))
    .bind(seeded.vo)
    .bind(seeded.first_committed.to_string())
    .fetch_one(&mut *tx)
    .await
    .expect("explain the version-at-time read");
    tx.rollback().await.expect("roll the explain back");

    let scans = scans(&plan);
    // H3: the version that was the latest at an instant is one descending probe on
    // (vo_id, committed_at DESC).
    assert!(
        scans
            .iter()
            .any(|scan| scan.index.as_deref() == Some("idx_version_hot_at_time")),
        "H3: version_at_time is served by its own descending commit index:\n{}",
        render(&scans)
    );
    assert_no_policy_qual(&plan, &scans);
}

#[tokio::test]
async fn the_if_match_check_probes_the_head_row_by_primary_key() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;

    let mut tx = explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}{}",
        meta::CURRENT_VERSION_META_SCOPED_SQL
    )))
    .bind(seeded.vo)
    .bind(seeded.ehr)
    .bind("COMPOSITION")
    .fetch_one(&mut *tx)
    .await
    .expect("explain the If-Match identity read");
    tx.rollback().await.expect("roll the explain back");

    let scans = scans(&plan);
    // H1: the ETag the If-Match compare needs is answered from the one mutable
    // row per object, by its primary key.
    let head = on(&scans, "vo_head");
    assert_eq!(head.len(), 1, "one vo_head probe:\n{}", render(&scans));
    assert_eq!(
        head[0].index.as_deref(),
        Some("pk_vo_head"),
        "H1: the If-Match check reaches the head row by primary key:\n{}",
        render(&scans)
    );
    assert_no_policy_qual(&plan, &scans);
}

/// The lookup the foreign-key trigger of `node` and `vo_attestation` runs on
/// the referenced `version` for every inserted row, as `pg_stat_statements`
/// records it (`PostgreSQL` docs § Foreign Keys,
/// <https://www.postgresql.org/docs/19/ddl-constraints.html#DDL-CONSTRAINTS-FK>).
const FK_VERSION_LOOKUP_SQL: &str = "SELECT 1 FROM version x \
     WHERE tier OPERATOR(pg_catalog.=) $1 AND vo_id OPERATOR(pg_catalog.=) $2 \
     AND sys_version OPERATOR(pg_catalog.=) $3 FOR KEY SHARE OF x";

/// Every `Index Cond` a plan tree applies to an index of `version_hot`.
fn version_hot_index_conds(node: &Value, out: &mut Vec<String>) {
    let on_version_hot = node
        .get("Index Name")
        .and_then(Value::as_str)
        .is_some_and(|index| index.contains("version_hot"));
    if on_version_hot && let Some(cond) = node.get("Index Cond").and_then(Value::as_str) {
        out.push(cond.to_owned());
    }
    for child in node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        version_hot_index_conds(child, out);
    }
}

#[tokio::test]
async fn the_foreign_key_check_of_a_node_row_probes_one_version() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));

    // Mostly single-version objects beside one long history: the statistics
    // under which the planner rated a scan of all of an object's versions as
    // cheap as the primary key (#4340).
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let body = composition("foreign-key lookup");
    for _ in 0..300 {
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("commit a single-version composition");
    }
    let mut head = svc
        .create_composition(ehr, uv(&body, "249", None))
        .await
        .expect("commit the long history's first version");
    for _ in 0..40 {
        let preceding = head.version_uid();
        head = svc
            .update_composition(ehr, head.vo_id, uv(&body, "251", Some(&preceding)))
            .await
            .expect("extend the long history");
    }
    pool.execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seeded corpus");

    let mut tx = explain_tx(&pool).await;
    // A session switches to the generic plan from its sixth check on when it
    // costs no more than the custom plans did (`PostgreSQL` docs § PREPARE).
    // Sent as a simple query: an extended-protocol bind would have to supply
    // the three parameters the generic plan leaves open.
    let generic: Value = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "EXPLAIN (GENERIC_PLAN, FORMAT JSON) {FK_VERSION_LOOKUP_SQL}"
    )))
    .fetch_one(&mut *tx)
    .await
    .expect("explain the generic foreign-key lookup")
    .try_get(0)
    .expect("EXPLAIN FORMAT JSON returns one json column");
    let custom: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}{FK_VERSION_LOOKUP_SQL}"
    )))
    .bind("hot")
    .bind(head.vo_id)
    .bind(head.sys_version)
    .fetch_one(&mut *tx)
    .await
    .expect("explain the foreign-key lookup of the long history's head");
    tx.rollback().await.expect("roll the explain back");

    for (shape, plan) in [("generic", &generic), ("custom", &custom)] {
        let root = plan
            .get(0)
            .and_then(|first| first.get("Plan"))
            .expect("EXPLAIN FORMAT JSON returns a one-element array carrying a Plan");
        let mut conds = Vec::new();
        version_hot_index_conds(root, &mut conds);
        assert!(
            !conds.is_empty() && conds.iter().all(|cond| cond.contains("sys_version")),
            "the {shape} plan of the foreign-key lookup bounds its version_hot index \
             scan by sys_version, so it reads one version however long the history: \
             {conds:?}\n{}",
            render(&scans(plan))
        );
    }
}

/// Every `version_hot` node of a plan tree: its `Index Cond`, if any, and the
/// rows its `Filter` dropped.
fn version_hot_probes(node: &Value, out: &mut Vec<(Option<String>, f64)>) {
    if node
        .get("Relation Name")
        .and_then(Value::as_str)
        .is_some_and(|relation| relation == "version_hot")
    {
        out.push((
            node.get("Index Cond")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            node.get("Rows Removed by Filter")
                .and_then(Value::as_f64)
                .unwrap_or_default(),
        ));
    }
    for child in node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        version_hot_probes(child, out);
    }
}

#[tokio::test]
async fn a_read_by_version_tree_id_probes_one_version() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));

    // Single-version objects beside one long history, as in the foreign-key
    // probe above; the read addresses a trunk version in the middle of it.
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let body = composition("tree id read");
    for _ in 0..300 {
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("commit a single-version composition");
    }
    let mut head = svc
        .create_composition(ehr, uv(&body, "249", None))
        .await
        .expect("commit the long history's first version");
    for _ in 0..60 {
        let preceding = head.version_uid();
        head = svc
            .update_composition(ehr, head.vo_id, uv(&body, "251", Some(&preceding)))
            .await
            .expect("extend the long history");
    }

    // A session switches to the generic plan from its sixth execution on when
    // it costs no more than the custom plans did (`PostgreSQL` docs § PREPARE),
    // so the generic plan is the one a pooled connection holds, with and
    // without statistics. Before any ANALYZE every candidate index of a custom
    // plan estimates one row at the same cost, which no index layout decides.
    let mut unbounded = Vec::new();
    for (statistics, modes) in [
        ("without ANALYZE", &["force_generic_plan"][..]),
        (
            "after ANALYZE",
            &["force_custom_plan", "force_generic_plan"][..],
        ),
    ] {
        if statistics == "after ANALYZE" {
            pool.execute("ANALYZE")
                .await
                .expect("give the planner statistics over the seeded corpus");
        }
        for mode in modes {
            let mut tx = explain_tx(&pool).await;
            tx.execute(sqlx::AssertSqlSafe(format!(
                "SET LOCAL plan_cache_mode = {mode}"
            )))
            .await
            .expect("set the plan cache mode");
            tx.execute(sqlx::AssertSqlSafe(format!(
                "PREPARE tree_read (uuid, int, int, int) AS {}",
                read::READ_VERSION_SQL
            )))
            .await
            .expect("prepare the by-tree read");
            let plan: Value = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "{EXPLAIN}EXECUTE tree_read ('{}', 30, 0, 0)",
                head.vo_id.0
            )))
            .fetch_one(&mut *tx)
            .await
            .expect("explain the by-tree read")
            .try_get(0)
            .expect("EXPLAIN FORMAT JSON returns one json column");
            // A prepared statement outlives the transaction it was made in.
            tx.execute("DEALLOCATE tree_read")
                .await
                .expect("drop the prepared by-tree read");
            tx.rollback().await.expect("roll the explain back");

            let root = plan
                .get(0)
                .and_then(|first| first.get("Plan"))
                .expect("EXPLAIN FORMAT JSON returns a one-element array carrying a Plan");
            let mut probes = Vec::new();
            version_hot_probes(root, &mut probes);
            let bounded = matches!(
                probes.as_slice(),
                [(Some(cond), removed)]
                    if ["vo_id", "trunk_version"].iter().all(|column| cond.contains(column))
                        && removed.abs() < f64::EPSILON
            );
            if !bounded {
                unbounded.push(format!(
                    "{statistics}, {mode}: {probes:?}\n{}",
                    render(&scans(&plan))
                ));
            }
        }
    }
    assert!(
        unbounded.is_empty(),
        "the by-tree read reaches its version through an index on the tree id columns \
         and filters out no other version of the object:\n{}",
        unbounded.join("\n")
    );
}

#[tokio::test]
async fn the_revision_history_walks_one_object_by_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;

    let mut tx = explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}{}",
        meta::ALL_VERSION_META_SQL
    )))
    .bind(seeded.vo)
    .fetch_one(&mut *tx)
    .await
    .expect("explain the revision history");
    tx.rollback().await.expect("roll the explain back");

    let scans = scans(&plan);
    // H3: a revision history is the version rows of ONE object, reached by an
    // index on vo_id rather than by a scan of the tier.
    let hot = on(&scans, "version_hot");
    assert_eq!(hot.len(), 1, "one version_hot node:\n{}", render(&scans));
    assert_eq!(
        hot[0].index.as_deref(),
        Some("idx_version_hot_lineage_tip"),
        "H3: the history walks the vo_id-leading index over one object's rows:\n{}",
        render(&scans)
    );
    assert!(
        (hot[0].rows - 3.0).abs() < f64::EPSILON,
        "the seeded container's three versions come back:\n{}",
        render(&scans)
    );
    assert_no_policy_qual(&plan, &scans);
}

#[tokio::test]
async fn a_point_read_on_the_partitioned_parent_probes_both_partitions() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;

    let mut tx = explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}{}",
        read::READ_VERSION_BY_ORDINAL_SQL
    )))
    .bind(seeded.vo)
    .bind(seeded.sys_version)
    .fetch_one(&mut *tx)
    .await
    .expect("explain the by-ordinal point read");
    tx.rollback().await.expect("roll the explain back");

    let scans = scans(&plan);
    // H5: a point read names no tier, so both partitions are probed and one of
    // them returns nothing — the stated cost of partitioning by tier.
    let hot = on(&scans, "version_hot");
    let cold = on(&scans, "version_cold");
    assert_eq!(hot.len(), 1, "one hot probe:\n{}", render(&scans));
    assert_eq!(cold.len(), 1, "one cold probe:\n{}", render(&scans));
    assert!(
        hot[0].index.is_some() && cold[0].index.is_some(),
        "H5: both probes go through an index, not a partition scan:\n{}",
        render(&scans)
    );
    assert!(
        cold[0].rows.abs() < f64::EPSILON && hot[0].rows > 0.0,
        "H5: the second probe is the empty one — the archived EHR holds no \
         version of this object:\n{}",
        render(&scans)
    );
    assert_no_policy_qual(&plan, &scans);
}

// ── the head-row update ──────────────────────────────────────────────────────

/// `(n_tup_upd, n_tup_hot_upd)` of `clinical.vo_head`.
///
/// The session's statistics snapshot is dropped first: a session reuses the
/// snapshot it first read within a transaction
/// (<https://www.postgresql.org/docs/19/monitoring-stats.html>).
async fn head_update_counters(pool: &PgPool) -> (i64, i64) {
    drop(
        sqlx::query("SELECT pg_stat_clear_snapshot()")
            .execute(pool)
            .await,
    );
    sqlx::query_as(
        "SELECT n_tup_upd, n_tup_hot_upd FROM pg_stat_user_tables \
         WHERE schemaname = 'clinical' AND relname = 'vo_head'",
    )
    .fetch_one(pool)
    .await
    .expect("read the vo_head update counters")
}

/// Head-row updates the heap-only assertion counts.
const SUPERSESSIONS: i64 = 3;

#[tokio::test]
async fn the_head_row_update_is_heap_only() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let body = composition("heap-only head");
    let mut committed = svc
        .create_composition(ehr, uv(&body, "249", None))
        .await
        .expect("commit the first version");

    let (upd_before, hot_before) = head_update_counters(&pool).await;
    for _ in 0..SUPERSESSIONS {
        let preceding = committed.version_uid();
        committed = svc
            .update_composition(ehr, committed.vo_id, uv(&body, "251", Some(&preceding)))
            .await
            .expect("supersede the current version");
    }

    // A backend flushes its pending statistics when it next goes idle, so the
    // counters are polled until the supersessions have arrived rather than
    // read once after a guessed delay.
    let mut counters = head_update_counters(&pool).await;
    for _ in 0..100u32 {
        if counters.0 - upd_before >= SUPERSESSIONS {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        counters = head_update_counters(&pool).await;
    }
    let (updated, heap_only) = (counters.0 - upd_before, counters.1 - hot_before);
    assert!(
        updated >= SUPERSESSIONS,
        "the supersessions reached the statistics collector: {updated} updates recorded"
    );
    // H1: the columns a commit writes on the head row are in no index, so every
    // one of those updates is heap-only — no index insert, and the new tuple
    // stays on its own page ("Heap-Only Tuples (HOT)",
    // <https://www.postgresql.org/docs/19/storage-hot.html>).
    assert_eq!(
        heap_only, updated,
        "H1: every commit's head-row update is heap-only ({heap_only} of {updated})"
    );
}

// ── AQL ──────────────────────────────────────────────────────────────────────

/// Lower an AQL statement to the SQL the engine runs, scoped to `ehr_ids`
/// (empty = the population).
pub(crate) fn aql_sql(aql: &str, ehr_ids: Vec<EhrId>) -> ferroehr::aql::sql::PreparedQuery {
    aql_sql_limited(aql, ehr_ids, None)
}

/// [`aql_sql`] with a row limit, as REST `fetch` or AQL `LIMIT` sets it.
fn aql_sql_limited(
    aql: &str,
    ehr_ids: Vec<EhrId>,
    limit: Option<i64>,
) -> ferroehr::aql::sql::PreparedQuery {
    aql_sql_with(aql, &Params::default(), ehr_ids, limit)
}

/// [`aql_sql_limited`] with the query parameters bound.
pub(crate) fn aql_sql_with(
    aql: &str,
    params: &Params,
    ehr_ids: Vec<EhrId>,
    limit: Option<i64>,
) -> ferroehr::aql::sql::PreparedQuery {
    aql_sql_for(
        aql,
        params,
        (ehr_ids, limit),
        ferroehr::aql::sql::readers::PolicyParties::Served,
    )
}

/// [`aql_sql_with`] for a caller `policy_parties` describes.
fn aql_sql_for(
    aql: &str,
    params: &Params,
    (ehr_ids, limit): (Vec<EhrId>, Option<i64>),
    policy_parties: ferroehr::aql::sql::readers::PolicyParties,
) -> ferroehr::aql::sql::PreparedQuery {
    aql_sql_owning(aql, params, (ehr_ids, limit), policy_parties, None)
}

/// [`aql_sql_for`] for a caller whose own records by the party binding are
/// `own_records`.
fn aql_sql_owning(
    aql: &str,
    params: &Params,
    (ehr_ids, limit): (Vec<EhrId>, Option<i64>),
    policy_parties: ferroehr::aql::sql::readers::PolicyParties,
    own_records: Option<ferroehr::aql::sql::own_records::OwnRecords>,
) -> ferroehr::aql::sql::PreparedQuery {
    let ast = openehr_query::parser::parse_str(aql).expect("the AQL parses");
    let ir = ferroehr::aql::plan(&ast, params, SpecProfile::default()).expect("the AQL plans");
    let ctx = SqlCtx {
        ehr_ids,
        ehr_scope_kind: ferroehr::aql::sql::EhrScopeKind::Named,
        ehr_access: ferroehr::access_eval::condition::AccessCondition::default(),
        limit,
        offset: None,
        archetype_lineage: Arc::new(ArchetypeLineage::default()),
        policy_parties,
        access_settings: ferroehr::aql::sql::readers::EhrAccessReaders::Every,
        own_records,
        caseload: None,
        care_relationships: ferroehr::aql::sql::readers::CareRelationships::default(),
        composition_reads: ferroehr::aql::sql::composition_reads::CompositionReads::Every,
    };
    ferroehr::aql::sql::build(&ir, params, &ctx).expect("the AQL lowers to SQL")
}

/// `EXPLAIN` a lowered AQL statement inside a rolled-back transaction.
pub(crate) async fn explain_aql(
    pool: &PgPool,
    prepared: ferroehr::aql::sql::PreparedQuery,
) -> Value {
    let mut tx = explain_tx(pool).await;
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("{EXPLAIN}{}", prepared.sql)),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the AQL statement");
    tx.rollback().await.expect("roll the explain back");
    plan
}

/// Supersessions of each composition in the population test's seed: a
/// history long enough that reading every version costs the planner more
/// than probing one per object, as it does on a store whose objects are
/// edited (#3453). Over the default seed the two plans tie, and the
/// planner read the whole partition once (#5464).
const LONG_HISTORY: u32 = 12;

/// The CONTAINS chain both AQL tests run: every COMPOSITION of the store.
const CONTAINS_AQL: &str = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";

#[tokio::test]
async fn aql_over_one_ehr_reads_the_hot_partition_only() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;

    // The uid of each composition comes off its version row, so the chain
    // reads no node at all; the name reads the root node.
    for (aql, nodes) in [
        (CONTAINS_AQL, Vec::new()),
        (
            "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c",
            vec!["node_hot"],
        ),
    ] {
        let plan = explain_aql(&pool, aql_sql(aql, vec![seeded.ehr])).await;
        let scans = scans(&crate::served_q::query_plan(&plan));
        // H4: the emitter writes `tier = 'hot'` as a literal, so at most one
        // partition of each partitioned relation is left in the plan — the
        // cold ones are pruned at plan time and never appear at all.
        assert_eq!(
            partitions(&scans, "node"),
            nodes,
            "H4: {aql} over one EHR reads the hot node partition and no other:\n{}",
            render(&scans)
        );
        assert_eq!(
            partitions(&scans, "version"),
            vec!["version_hot"],
            "H4: and the hot version partition and no other:\n{}",
            render(&scans)
        );
        assert_head_join_by_key(&scans);
        assert!(
            scans
                .iter()
                .filter(|scan| scan.relation.starts_with("node")
                    || scan.relation.starts_with("version"))
                .all(|scan| scan.index.is_some()),
            "H4: an EHR-scoped CONTAINS enters through an index, not a partition \
             scan:\n{}",
            render(&scans)
        );
        assert_no_policy_qual(&plan, &scans);
    }
}

#[tokio::test]
async fn aql_over_the_population_reads_the_hot_partition_only() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    seed_with_history(&svc, &pool, LONG_HISTORY).await;

    let plan = explain_aql(&pool, aql_sql(CONTAINS_AQL, Vec::new())).await;
    let scans = scans(&plan);
    // H4: a population query is unaffected by the archive's size, because the
    // cold partitions are pruned at plan time rather than filtered at run time.
    assert_eq!(
        partitions(&scans, "node"),
        vec!["node_hot"],
        "H4: a population query reads the hot node partition and no other:\n{}",
        render(&scans)
    );
    assert_eq!(
        partitions(&scans, "version"),
        vec!["version_hot"],
        "H4: and the hot version partition and no other:\n{}",
        render(&scans)
    );
    assert_head_join_by_key(&scans);
    assert_version_probed_per_object(&scans);
    // H9: nothing attaches a row-security qual to the population scan.
    assert_no_policy_qual(&plan, &scans);
}

/// A population query of a caller whose own records the EHDS Art. 3(3) delay
/// holds (#6108) reads the same partitions with the same joins as one with
/// no delay: the own-record check reads the `ehr` row of a held object by
/// its key and nothing else.
#[tokio::test]
async fn aql_over_the_population_holds_the_delay_on_own_records_by_key() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    seed_with_history(&svc, &pool, LONG_HISTORY).await;
    sqlx::query(
        "UPDATE clinical.vo_head SET person_withheld_until = now() + interval '1 day' \
         WHERE vo_id IN (SELECT vo_id FROM clinical.vo_head ORDER BY vo_id LIMIT 3)",
    )
    .execute(&pool)
    .await
    .expect("hold three objects from the person");
    let person = uuid::Uuid::now_v7().to_string();
    let own = ferroehr::aql::sql::own_records::OwnRecords {
        subjects: Arc::from(vec![(person, "demographic".to_owned())]),
    };
    let prepared = aql_sql_owning(
        CONTAINS_AQL,
        &Params::default(),
        (Vec::new(), None),
        ferroehr::aql::sql::readers::PolicyParties::Served,
        Some(own),
    );
    let plan = explain_aql(&pool, prepared).await;
    let scans = scans(&plan);
    assert_eq!(
        partitions(&scans, "node"),
        vec!["node_hot"],
        "{}",
        render(&scans)
    );
    assert_eq!(
        partitions(&scans, "version"),
        vec!["version_hot"],
        "{}",
        render(&scans)
    );
    assert_head_join_by_key(&scans);
    assert_version_probed_per_object(&scans);
    let probes: Vec<&Scan> = scans.iter().filter(|scan| scan.relation == "ehr").collect();
    assert!(
        probes
            .iter()
            .all(|scan| scan.index.is_some() && scan.node_type != "Seq Scan"),
        "the own-record check reads the ehr row by its key:\n{}",
        render(&scans)
    );
}

/// The archetype columns carry one statistics object in each store, so the
/// planner sees that an archetype fixes its RM type, entity and major version
/// instead of multiplying their selectivities (PostgreSQL 19, "Extended
/// Statistics"; clinical #4399, party #4437).
#[tokio::test]
async fn the_archetype_columns_carry_dependency_statistics() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    for schema in ["clinical", "party"] {
        let (columns, kinds): (Vec<String>, Vec<String>) = sqlx::query_as(
            "SELECT ARRAY(SELECT a.attname::text FROM unnest(s.stxkeys) AS k(n) \
                      JOIN pg_attribute a ON a.attrelid = s.stxrelid AND a.attnum = k.n \
                      ORDER BY a.attnum), \
                s.stxkind::text[] \
         FROM pg_statistic_ext s \
         WHERE s.stxname = 'st_node_hot_archetype' \
           AND s.stxrelid = $1::regclass",
        )
        .bind(format!("{schema}.node_hot"))
        .fetch_one(&pool)
        .await
        .expect("the archetype statistics object of each store exists");
        assert_eq!(
            columns,
            ["rm_type", "arch_entity", "arch_concept", "arch_major"],
            "{schema}"
        );
        assert!(
            kinds.contains(&"f".to_owned()),
            "{schema} dependencies: {kinds:?}"
        );
        assert!(
            kinds.contains(&"m".to_owned()),
            "{schema} most common values: {kinds:?}"
        );
    }
}

/// A population count of a whole object reads no node row (#4286).
///
/// `COUNT(c)` and `COUNT(*)` ask only whether each COMPOSITION is there
/// (QUERY master03 §COUNT), which the current version row of an object that
/// is not logically deleted answers; probing `node` for every root row cost
/// 25 s at 500 000 compositions.
#[tokio::test]
async fn a_population_count_of_whole_objects_reads_no_node() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    seed(&svc, &pool).await;

    for aql in [
        "SELECT count(c) FROM EHR e CONTAINS COMPOSITION c",
        "SELECT count(*) FROM EHR e CONTAINS COMPOSITION c",
    ] {
        let plan = explain_aql(&pool, aql_sql(aql, Vec::new())).await;
        let scans = scans(&plan);
        assert!(
            partitions(&scans, "node").is_empty(),
            "{aql} reads no node partition:\n{}",
            render(&scans)
        );
        assert_eq!(
            partitions(&scans, "version"),
            vec!["version_hot"],
            "{aql} reads the hot version partition:\n{}",
            render(&scans)
        );
    }
}

/// The `LATEST_VERSION` binding under `CONTAINS` costs one key probe per
/// object, not a walk of its trunk (#3453).
fn assert_head_join_by_key(scans: &[Scan]) {
    let heads = on(scans, "vo_head");
    assert!(
        !heads.is_empty()
            && heads.iter().all(|s| {
                s.index.as_deref() == Some("pk_vo_head")
                    || (s.index.as_deref() == Some("idx_vo_head_ehr_kind")
                        && s.index_cond
                            .as_deref()
                            .is_some_and(|c| c.contains("ehr_id")))
            }),
        "#3453, #7553: the head row is reached by its primary key, or as one of the heads \
         of the EHRs the statement names:\n{}",
        render(scans)
    );
    for version in on(scans, "version_hot") {
        assert_ne!(
            version.index.as_deref(),
            Some("idx_version_hot_at_time"),
            "#3453: LATEST_VERSION must not walk the trunk through the at-time index:\n{}",
            render(scans)
        );
        assert!(
            version.blocks_per_loop() <= 8.0,
            "#3453: a version probe costs a key lookup, not a walk ({} buffers a loop):\n{}",
            version.blocks_per_loop(),
            render(scans)
        );
    }
}

/// The version row of each head is probed with its object's `vo_id` bound
/// (#3453, #5464).
fn assert_version_probed_per_object(scans: &[Scan]) {
    let versions = on(scans, "version_hot");
    assert!(
        !versions.is_empty()
            && versions.iter().all(|version| {
                version
                    .index_cond
                    .as_deref()
                    .is_some_and(|cond| cond.contains("(vo_id = "))
            }),
        "#3453: the version row is probed by its object's key, not read off a scan of \
         every version:\n{}",
        render(scans)
    );
}

/// The newest compositions of the population, the first page: the ordering
/// key is the promoted start time of every COMPOSITION root.
const NEWEST_AQL: &str = "SELECT c/uid/value, c/context/start_time/value \
     FROM EHR e CONTAINS COMPOSITION c \
     ORDER BY c/context/start_time/value DESC, c/uid/value ASC";

/// Compositions of the newest-page test with a start time each, more than
/// the page holds, so reading the page off the index and sorting every
/// composition differ by the rows left unread.
const DATED_COMPOSITIONS: u32 = 120;

/// A composition named `name` whose `EVENT_CONTEXT` starts at `start`.
fn dated_composition(name: &str, start: &str) -> Value {
    let mut c = composition(name);
    c["context"] = json!({
        "_type": "EVENT_CONTEXT",
        "start_time": { "_type": "DV_DATE_TIME", "value": start },
        "setting": {
            "_type": "DV_CODED_TEXT",
            "value": "other care",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": "238"
            }
        }
    });
    c
}

/// Beside the store of [`seed`], one EHR with [`DATED_COMPOSITIONS`]
/// compositions a minute apart, each with a link to every one of `targets`,
/// and the statistics over them.
async fn seed_dated(svc: &FerroEhrService, pool: &PgPool, targets: &[&str]) {
    seed(svc, pool).await;
    commit_dated(svc, targets).await;
    pool.execute("ANALYZE")
        .await
        .expect("give the planner statistics over the dated compositions");
    ferroehr::db::parent_statistics::refresh_pools(
        &ferroehr::db::domain::DomainPools::from_shared(pool),
    )
    .await
    .expect("analyze the partitioned parents");
}

/// One EHR with [`DATED_COMPOSITIONS`] compositions a minute apart, each with
/// a link to every one of `targets`.
async fn commit_dated(svc: &FerroEhrService, targets: &[&str]) {
    let ehr = crate::fixtures::create_ehr(svc).await;
    for minute in 0..DATED_COMPOSITIONS {
        let start = format!(
            "2026-01-01T{:02}:{:02}:00Z",
            minute.div_euclid(60),
            minute.rem_euclid(60)
        );
        let mut dated = dated_composition(&format!("dated {minute}"), &start);
        if !targets.is_empty() {
            dated["links"] = targets
                .iter()
                .map(|target| {
                    json!({
                        "_type": "LINK",
                        "meaning": { "_type": "DV_TEXT", "value": "issue" },
                        "type": { "_type": "DV_TEXT", "value": "clinical" },
                        "target": { "_type": "DV_EHR_URI", "value": target }
                    })
                })
                .collect();
        }
        svc.create_composition(ehr, uv(&dated, "249", None))
            .await
            .expect("commit a dated composition");
    }
}

/// Holds the page of ten rows of `aql` over the population to the start-time
/// index, read no further than the page needs.
async fn assert_page_off_the_start_time_index(pool: &PgPool, aql: &str) {
    let plan = explain_aql(pool, aql_sql_limited(aql, Vec::new(), Some(10))).await;
    let scans = scans(&plan);
    let entry = on(&scans, "node_hot")
        .into_iter()
        .filter(|s| s.index.as_deref() == Some("idx_node_hot_composition_start"))
        .collect::<Vec<_>>();
    assert!(
        !entry.is_empty(),
        "#4090: {aql} enters through the start-time index:\n{}",
        render(&scans)
    );
    assert!(
        entry
            .iter()
            .all(|s| s.rows * s.loops < f64::from(DATED_COMPOSITIONS)),
        "#4090: {aql} stops reading the index at the limit, short of the {DATED_COMPOSITIONS} \
         dated compositions:\n{}",
        render(&scans)
    );
}

/// A population-wide ordered page reads the compositions in start-time order
/// from `idx_node_hot_composition_start` and stops at the limit, so its cost
/// does not grow with the number of compositions (#4090).
#[tokio::test]
async fn the_newest_compositions_page_reads_the_start_time_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    seed_dated(&svc, &pool, &[]).await;
    assert_page_off_the_start_time_index(&pool, NEWEST_AQL).await;
}

/// The root plan node of `plan`.
fn root_plan(plan: &Value) -> &Value {
    plan.pointer("/0/Plan").expect("the plan has a root node")
}

/// The plan PostgreSQL keeps for a page that states no value costs what the
/// plan of one execution costs, so it is kept after the first executions and
/// the page is not planned again on every request; the sorted page enters by
/// the start-time index in it (#8471).
///
/// PostgreSQL 18, "PREPARE", Notes: the generic plan is kept when its
/// estimated cost is not much more than that of the custom plans.
#[tokio::test]
async fn a_page_that_states_no_value_keeps_the_plan_of_one_execution() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    seed_dated(&svc, &pool, &[]).await;
    let cost = |plan: &Value| {
        root_plan(plan)
            .get("Total Cost")
            .and_then(Value::as_f64)
            .expect("the root node states its cost")
    };
    for (aql, index) in [
        (NEWEST_AQL, Some("idx_node_hot_composition_start")),
        (CONTAINS_AQL, None),
    ] {
        let prepared = aql_sql_limited(aql, Vec::new(), Some(2));
        let mut tx = explain_tx(&pool).await;
        let kept: Value = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "EXPLAIN (GENERIC_PLAN, FORMAT JSON) {}",
            prepared.sql
        )))
        .fetch_one(&mut *tx)
        .await
        .expect("explain the generic plan")
        .try_get(0)
        .expect("EXPLAIN FORMAT JSON returns one json column");
        let once: Value = sqlx::query_scalar_with(
            sqlx::AssertSqlSafe(format!("EXPLAIN (FORMAT JSON) {}", prepared.sql)),
            prepared.values,
        )
        .fetch_one(&mut *tx)
        .await
        .expect("explain the plan of one execution");
        tx.rollback().await.expect("roll the explain back");
        eprintln!("{aql}: generic {} custom {}", cost(&kept), cost(&once));
        assert!(
            cost(&kept) <= cost(&once) * 1.01,
            "#8471: {aql}: the generic plan costs {}, the plan of one execution {}:\n{kept:#}",
            cost(&kept),
            cost(&once)
        );
        if let Some(index) = index {
            assert!(
                kept.to_string().contains(index),
                "#8471: {aql}: the generic plan enters by {index}:\n{kept:#}"
            );
        }
    }
}

/// A new store's first queries plan on what it holds: once the refresh that
/// follows its growth ran, with no other `ANALYZE`, the same page reads the
/// start-time index and stops at its limit (#8471).
#[tokio::test]
async fn a_store_that_just_grew_reads_the_newest_page_off_the_start_time_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    crate::bulk_statistics::without_autovacuum(&pool).await;
    // NOTE: PostgreSQL 18, §27.2, a backend reports its changed rows at the latest when it exits.
    let writer = PgPool::connect(db.url()).await.expect("the writer's pool");
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&writer));
    commit_dated(&svc, &[]).await;
    drop(svc);
    writer.close().await;
    let reported = || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT n_mod_since_analyze = (SELECT count(*) FROM clinical.node_hot) \
             FROM pg_stat_all_tables WHERE schemaname = 'clinical' AND relname = 'node_hot'",
        )
        .fetch_one(&pool)
        .await
        .expect("the statistics state of the nodes reads")
    };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    while !reported().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the changed rows reach the statistics"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let grown = ferroehr::db::parent_statistics::refresh_grown(&pools)
        .await
        .expect("refresh the stores that grew");
    for table in ["clinical.node", "clinical.node_hot"] {
        assert!(
            grown.analyzed.iter().any(|analyzed| analyzed == table),
            "{table} is analyzed: {grown:?}"
        );
    }
    assert_page_off_the_start_time_index(&pool, NEWEST_AQL).await;

    let again = ferroehr::db::parent_statistics::refresh_grown(&pools)
        .await
        .expect("refresh the stores again");
    assert!(
        !again.analyzed.iter().any(|table| table == "clinical.node"),
        "a parent no write moved since is left alone: {again:?}"
    );
}

/// The same page with a list inside each composition opened into rows, or
/// tested, still stops at its limit: the planner takes an opened list for a
/// thousand rows, which moves no entry off its index and opens no list of a
/// composition past the page (#8439).
#[tokio::test]
async fn a_page_over_a_list_in_each_composition_reads_the_start_time_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    seed_dated(&svc, &pool, &["ehr://x/1", "ehr://x/2"]).await;
    let from = "FROM EHR e CONTAINS COMPOSITION c";
    let newest = "ORDER BY c/context/start_time/value DESC";
    for aql in [
        format!("SELECT c/uid/value, c/links/target/value {from} {newest}"),
        format!(
            "SELECT c/uid/value, c/links/target/value {from} \
             WHERE c/links/target/value = 'ehr://x/2' {newest}"
        ),
        format!("SELECT c/uid/value {from} WHERE c/links/target/value = 'ehr://x/2' {newest}"),
    ] {
        assert_page_off_the_start_time_index(&pool, &aql).await;
    }
}

/// Every node type anywhere in a plan tree, outermost first.
fn node_types(node: &Value, out: &mut Vec<String>) {
    if let Some(node_type) = node.get("Node Type").and_then(Value::as_str) {
        out.push(node_type.to_owned());
    }
    for child in node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        node_types(child, out);
    }
}

/// Holds every sort beside the query proper of a served-facts statement
/// (#6839) to the page it served: on the statement's own line, at most one
/// `Sort`, directly above the scan of `q`; inside the facts, sorts over the
/// served rows alone, reading no relation.
fn assert_sorts_only_the_page(plan: &Value, aql: &str) {
    fn reads_a_relation(node: &Value) -> bool {
        node.get("Relation Name").is_some()
            || node
                .get("Plans")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(reads_a_relation)
    }
    fn walk(node: &Value, in_facts: bool, page_sorts: &mut usize, aql: &str) {
        let in_facts = in_facts || node.get("Subplan Name").is_some();
        let children: Vec<&Value> = node
            .get("Plans")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .collect();
        if node.get("Node Type").and_then(Value::as_str) == Some("Sort") {
            if in_facts {
                assert!(
                    !reads_a_relation(node),
                    "#6839: {aql}: a sort of the facts reads the served rows alone:\n{node:#}"
                );
            } else {
                *page_sorts += 1;
                let above_q = matches!(children.as_slice(), [only]
                    if only.get("Node Type").and_then(Value::as_str) == Some("CTE Scan")
                        && only.get("CTE Name").and_then(Value::as_str) == Some("q"));
                assert!(
                    above_q,
                    "#6839: {aql}: the statement sorts only the scan of q:\n{node:#}"
                );
            }
        }
        for child in children {
            walk(child, in_facts, page_sorts, aql);
        }
    }
    let beside = crate::served_q::beside_query(plan);
    let mut page_sorts = 0;
    walk(&beside[0]["Plan"], false, &mut page_sorts, aql);
    assert!(
        page_sorts <= 1,
        "#6839: {aql}: the page is sorted at most once beside q:\n{beside:#}"
    );
}

/// `EXPLAIN` an ordered population page under the server's own settings, plus
/// `extra` (a `SET LOCAL`), inside a rolled-back transaction.
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn explain_ordered_page(pool: &PgPool, aql: &str, extra: Option<&str>) -> Value {
    let prepared = aql_sql_limited(aql, Vec::new(), Some(5));
    let mut tx = pool.begin().await.expect("begin the explain transaction");
    if let Some(setting) = extra {
        tx.execute(sqlx::AssertSqlSafe(setting.to_owned()))
            .await
            .expect("apply the planner setting");
    }
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("{EXPLAIN}{}", prepared.sql)),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the ordered page");
    tx.rollback().await.expect("roll the explain back");
    plan
}

/// A population page ordered by the version uid runs in one backend, and
/// `idx_version_hot_uid` hands the versions over in that order (#4429).
#[tokio::test]
async fn a_page_ordered_by_the_version_uid_reads_the_uid_index_serially() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    seed(&svc, &pool).await;

    for direction in ["ASC", "DESC"] {
        let aql = format!(
            "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
             ORDER BY c/uid/value {direction}"
        );
        let plan = explain_ordered_page(&pool, &aql, None).await;
        let mut types = Vec::new();
        node_types(
            plan.get(0)
                .and_then(|first| first.get("Plan"))
                .unwrap_or(&Value::Null),
            &mut types,
        );
        assert!(
            !types.iter().any(|t| t.starts_with("Gather")),
            "#4429: {aql} starts no parallel worker: {types:?}"
        );

        let plan = explain_ordered_page(&pool, &aql, Some("SET LOCAL enable_sort = off")).await;
        let query = crate::served_q::query_plan(&plan);
        let scans = scans(&query);
        assert!(
            on(&scans, "version_hot")
                .iter()
                .any(|s| s.index.as_deref() == Some("idx_version_hot_uid")),
            "#4429: {aql} can read the versions in uid order from the uid index:\n{}",
            render(&scans)
        );
        let mut types = Vec::new();
        node_types(
            query
                .get(0)
                .and_then(|first| first.get("Plan"))
                .unwrap_or(&Value::Null),
            &mut types,
        );
        assert!(
            !types.iter().any(|t| t == "Sort" || t.starts_with("Gather")),
            "#4429: {aql} reads its order off the index, with no sort: {types:?}"
        );
        assert_sorts_only_the_page(&plan, &aql);
    }
}

/// A template predicate on a COMPOSITION reads `idx_version_hot_template`
/// instead of extracting the template id from every root (#4090).
#[tokio::test]
async fn a_template_predicate_reads_the_template_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    seed(&svc, &pool).await;

    let plan = explain_aql(
        &pool,
        aql_sql_limited(
            "SELECT c FROM EHR e CONTAINS COMPOSITION c \
             WHERE c/archetype_details/template_id/value = 'no.such.template'",
            Vec::new(),
            Some(500),
        ),
    )
    .await;
    let scans = scans(&plan);
    assert!(
        on(&scans, "version_hot")
            .iter()
            .any(|s| s.index.as_deref() == Some("idx_version_hot_template")),
        "#4090: the template predicate enters through the template index:\n{}",
        render(&scans)
    );
}

/// A `LIKE` on a COMPOSITION's template id, literal or bound, reads the
/// `version_hot.template_id` column through its index and walks no node
/// fragment for the template id (#5082).
#[tokio::test]
async fn a_template_like_reads_the_template_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    seed(&svc, &pool).await;

    let params = Params::default().with("pattern", ParamValue::Str("no.such.v1.*".to_owned()));
    for aql in [
        "SELECT c FROM EHR e CONTAINS COMPOSITION c \
         WHERE c/archetype_details/template_id/value LIKE 'no.such.v1.*'",
        "SELECT c FROM EHR e CONTAINS COMPOSITION c \
         WHERE c/archetype_details/template_id/value LIKE $pattern",
    ] {
        let plan = explain_aql(&pool, aql_sql_with(aql, &params, Vec::new(), Some(500))).await;
        let scans = scans(&plan);
        assert!(
            on(&scans, "version_hot")
                .iter()
                .any(|s| s.index.as_deref() == Some("idx_version_hot_template")),
            "#5082: {aql} enters through the template index:\n{}",
            render(&scans)
        );
    }
}

// ── the commit-time range ────────────────────────────────────────────────────

/// A commit-time range over the append-only version store — the shape
/// `idx_version_hot_committed_brin` is declared for.
///
/// The index exists because `committed_at` is physically correlated with
/// insertion order on a table no row is ever updated in, which is the case BRIN
/// is for (<https://www.postgresql.org/docs/19/brin-intro.html>). The statement
/// names no tier, so it reads both partitions: every shipped time-window
/// listing filters the `commit_audit.time_committed` copy of the same instant
/// instead of this column, so what this test pins is that the index still
/// serves the range it was declared for.
const COMMITTED_RANGE_SQL: &str =
    "SELECT count(*) FROM version WHERE committed_at >= $1::timestamptz";

#[tokio::test]
async fn a_commit_time_range_serves_from_the_brin_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;

    let mut tx = explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}{COMMITTED_RANGE_SQL}"
    )))
    .bind(seeded.first_committed.to_string())
    .fetch_one(&mut *tx)
    .await
    .expect("explain the commit-time range");
    tx.rollback().await.expect("roll the explain back");

    let scans = scans(&plan);
    // H7: the range is served by a bitmap scan over the BRIN index — a BRIN
    // index can only ever be reached that way (PostgreSQL 19, "BRIN Indexes").
    let hot = on(&scans, "version_hot");
    assert_eq!(hot.len(), 1, "one version_hot node:\n{}", render(&scans));
    assert_eq!(
        hot[0].node_type,
        "Bitmap Heap Scan",
        "H7: the commit-time range is a bitmap heap scan:\n{}",
        render(&scans)
    );
    assert_eq!(
        hot[0].index.as_deref(),
        Some("idx_version_hot_committed_brin"),
        "H7: the bitmap comes from the BRIN index on committed_at:\n{}",
        render(&scans)
    );
    // The cold partition is read sequentially, and deliberately so: it carries
    // the primary key and the tree uniqueness alone, no commit-time index, so
    // no other path exists for this predicate — which is what "cannot suppress
    // sequential scans entirely" means here
    // (<https://www.postgresql.org/docs/19/runtime-config-query.html>).
    let cold = on(&scans, "version_cold");
    assert_eq!(cold.len(), 1, "one version_cold node:\n{}", render(&scans));
    assert!(
        cold[0].index.is_none(),
        "the archived tier carries no commit-time index:\n{}",
        render(&scans)
    );
}

// ── the row estimate of a chain of path bindings ─────────────────────────────

/// The archetype of the OBSERVATION the binding-chain tests commit.
pub(crate) const WIDE_ARCHETYPE: &str = "openEHR-EHR-OBSERVATION.plan_shapes.v1";

/// The at-codes of the ELEMENTs under that OBSERVATION's one event.
const WIDE_ITEMS: [&str; 8] = [
    "at0004", "at0005", "at0006", "at0007", "at0008", "at0009", "at0010", "at0011",
];

/// The path from the OBSERVATION to the magnitude of the ELEMENT `item`.
pub(crate) fn wide_leaf(item: &str) -> String {
    format!("o/data[at0001]/events[at0002]/data[at0003]/items[{item}]/value/magnitude")
}

/// A COMPOSITION carrying one OBSERVATION whose one event holds a
/// `DV_QUANTITY` ELEMENT per [`WIDE_ITEMS`] entry, the shape of the storage
/// bench's wide projection.
pub(crate) fn wide_observation_composition(name: &str, magnitude: f64) -> Value {
    let items: Vec<Value> = WIDE_ITEMS
        .iter()
        .zip(0_u8..)
        .map(|(item, offset)| {
            json!({
                "_type": "ELEMENT",
                "name": { "_type": "DV_TEXT", "value": format!("reading {item}") },
                "archetype_node_id": item,
                "value": {
                    "_type": "DV_QUANTITY",
                    "magnitude": magnitude + f64::from(offset),
                    "units": "mm[Hg]"
                }
            })
        })
        .collect();
    let mut body = composition(name);
    let content = json!([{
        "_type": "OBSERVATION",
        "name": { "_type": "DV_TEXT", "value": "Readings" },
        "archetype_node_id": WIDE_ARCHETYPE,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": WIDE_ARCHETYPE },
            "rm_version": "1.1.0"
        },
        "language": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
            "code_string": "en"
        },
        "encoding": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "IANA_character-sets" },
            "code_string": "UTF-8"
        },
        "subject": { "_type": "PARTY_SELF" },
        "data": {
            "_type": "HISTORY",
            "name": { "_type": "DV_TEXT", "value": "History" },
            "archetype_node_id": "at0001",
            "origin": { "_type": "DV_DATE_TIME", "value": "2026-01-01T10:00:00Z" },
            "events": [{
                "_type": "POINT_EVENT",
                "name": { "_type": "DV_TEXT", "value": "Any event" },
                "archetype_node_id": "at0002",
                "time": { "_type": "DV_DATE_TIME", "value": "2026-01-01T10:00:00Z" },
                "data": {
                    "_type": "ITEM_TREE",
                    "name": { "_type": "DV_TEXT", "value": "Tree" },
                    "archetype_node_id": "at0003",
                    "items": items
                }
            }]
        }
    }]);
    body.as_object_mut()
        .expect("the composition fixture is a JSON object")
        .insert("content".to_owned(), content);
    body
}

/// Every `Plan Rows` estimate of a plan tree, its subplans included.
fn plan_row_estimates(node: &Value, out: &mut Vec<f64>) {
    if let Some(rows) = node.get("Plan Rows").and_then(Value::as_f64) {
        out.push(rows);
    }
    for child in node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        plan_row_estimates(child, out);
    }
}

/// A chain of path bindings is estimated at the rows it can produce, so its
/// cost neither picks the join order of a statement many times larger nor
/// switches on JIT compilation (#4430, #4431).
///
/// A planner estimate past `jit_above_cost` JIT-compiles the statement
/// (PostgreSQL 19 §30.2 "When to JIT?"). `jit` is off by default
/// (<https://www.postgresql.org/docs/19/runtime-config-query.html>), so the
/// test holds the total cost under `jit_above_cost` for a deployment that
/// turns it on. No binding chain's estimate can exceed the node rows the
/// store holds.
#[tokio::test]
async fn a_chain_of_path_bindings_is_estimated_at_the_rows_it_reads() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let mut ehrs = Vec::new();
    for index in 0..4_u8 {
        let ehr = crate::fixtures::create_ehr(&svc).await;
        for reading in 0..10_u8 {
            let body = wide_observation_composition(
                &format!("readings {index}.{reading}"),
                f64::from(reading) * 10.0,
            );
            svc.create_composition(ehr, uv(&body, "249", None))
                .await
                .expect("commit an observation");
        }
        ehrs.push(ehr);
    }
    pool.execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seeded corpus");
    let node_rows: i64 = sqlx::query_scalar("SELECT count(*) FROM node")
        .fetch_one(&pool)
        .await
        .expect("count the node rows");
    let jit_above_cost: f64 =
        sqlx::query_scalar("SELECT current_setting('jit_above_cost')::float8")
            .fetch_one(&pool)
            .await
            .expect("read jit_above_cost");

    let magnitude = wide_leaf(WIDE_ITEMS[0]);
    let ordered = format!(
        "SELECT c/uid/value, {magnitude} FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[{WIDE_ARCHETYPE}] \
         WHERE {magnitude} >= 0 ORDER BY {magnitude} DESC"
    );
    let wide = format!(
        "SELECT c/uid/value, {} FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[{WIDE_ARCHETYPE}]",
        WIDE_ITEMS.map(wide_leaf).join(", ")
    );
    let one_ehr = ehrs.first().copied().expect("a seeded EHR");
    for (name, prepared, expected) in [
        (
            "the ordered population page",
            aql_sql_limited(&ordered, Vec::new(), Some(50)),
            40,
        ),
        (
            "the wide projection over one EHR",
            aql_sql(&wide, vec![one_ehr]),
            10,
        ),
    ] {
        let plan = explain_aql(&pool, prepared).await;
        let root = plan
            .get(0)
            .expect("EXPLAIN FORMAT JSON returns a one-element array");
        let returned = root
            .pointer("/Plan/Actual Rows")
            .and_then(Value::as_f64)
            .expect("the root plan node reports its rows");
        assert!(
            (returned - f64::from(expected)).abs() < f64::EPSILON,
            "{name} returns {expected} rows, so the statement read what was seeded: {returned}"
        );
        let mut estimates = Vec::new();
        plan_row_estimates(root.get("Plan").expect("a Plan"), &mut estimates);
        let widest = estimates.iter().copied().fold(0.0, f64::max);
        let ceiling = f64::from(
            i32::try_from(node_rows).expect("a test seed holds fewer than 2^31 node rows"),
        );
        assert!(
            widest <= ceiling,
            "#4430, #4431: no plan node of {name} is estimated at more rows than the {node_rows} \
             node rows the store holds ({widest}):\n{}",
            render(&scans(&plan))
        );
        assert!(
            root.get("JIT").is_none(),
            "#4430, #4431: {name} is not JIT-compiled: {}",
            root.get("JIT").map_or_default(Value::to_string)
        );
        let cost = root
            .pointer("/Plan/Total Cost")
            .and_then(Value::as_f64)
            .expect("the root plan node reports its total cost");
        assert!(
            cost < jit_above_cost,
            "#4430, #4431: {name} costs {cost}, under the jit_above_cost of {jit_above_cost} \
             a deployment with jit on compiles from"
        );
    }
}

// ── a projection over named EHRs whatever the archetype statistics (#4487) ──

/// `EXPLAIN` `prepared` inside a rolled-back transaction after `statistics`
/// re-collected the planner statistics of `node_hot` in that transaction.
async fn explain_after(
    pool: &PgPool,
    statistics: &str,
    prepared: ferroehr::aql::sql::PreparedQuery,
) -> Value {
    let mut tx = explain_tx(pool).await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(statistics))
        .execute(&mut *tx)
        .await
        .expect("re-collect the statistics for this transaction");
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("{EXPLAIN}{}", prepared.sql)),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the AQL statement");
    tx.rollback().await.expect("roll the explain back");
    plan
}

/// A projection over the EHRs its caller named reads those EHRs' objects
/// first and each object's own nodes after them, whatever the archetype
/// statistics say (#4487).
#[tokio::test]
async fn a_projection_over_named_ehrs_holds_its_plan_whatever_the_archetype_statistics() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let mut ehrs = Vec::new();
    for index in 0..8_u8 {
        let ehr = crate::fixtures::create_ehr(&svc).await;
        for reading in 0..5_u8 {
            let body = wide_observation_composition(
                &format!("readings {index}.{reading}"),
                f64::from(reading) * 10.0,
            );
            svc.create_composition(ehr, uv(&body, "249", None))
                .await
                .expect("commit an observation");
        }
        ehrs.push(ehr);
    }
    analyze_as_autovacuum(&pool).await;
    ferroehr::db::parent_statistics::refresh_pools(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    )
    .await
    .expect("refresh the partitioned parents' statistics");

    let wide = format!(
        "SELECT c/uid/value, {} FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[{WIDE_ARCHETYPE}]",
        WIDE_ITEMS.map(wide_leaf).join(", ")
    );
    let one_ehr = ehrs.first().copied().expect("a seeded EHR");
    let mut shapes = Vec::new();
    for (state, statistics) in [
        (
            "the whole most-common-value list",
            "ANALYZE clinical.node_hot",
        ),
        (
            "the list cut to one entry",
            "ALTER STATISTICS clinical.st_node_hot_archetype SET STATISTICS 1; \
             ANALYZE clinical.node_hot",
        ),
    ] {
        let plan = explain_after(&pool, statistics, aql_sql(&wide, vec![one_ehr])).await;
        let returned = plan
            .pointer("/0/Plan/Actual Rows")
            .and_then(Value::as_f64)
            .expect("the root plan node reports its rows");
        assert!(
            (returned - 5.0).abs() < f64::EPSILON,
            "{state}: the projection returns the named EHR's five observations: {returned}"
        );
        let scans = scans(&plan);
        assert!(
            on(&scans, "node_hot").iter().all(|scan| {
                scan.index.as_deref() != Some("idx_node_hot_ehr_entry")
                    || scan
                        .index_cond
                        .as_deref()
                        .is_some_and(|cond| cond.contains("ehr_id"))
            }),
            "#4487, {state}: a projection over a named EHR enters the archetype's rows of \
             that EHR alone, never every EHR's:\n{}",
            render(&scans)
        );
        let mut indexes: Vec<String> = scans
            .iter()
            .map(|scan| {
                format!(
                    "{} via {}",
                    scan.relation,
                    scan.index.as_deref().unwrap_or("-")
                )
            })
            .collect();
        indexes.sort_unstable();
        indexes.dedup();
        shapes.push((state, indexes, render(&scans)));
    }
    let (_, whole, whole_plan) = shapes.first().expect("the whole list was explained");
    let (_, cut, cut_plan) = shapes.get(1).expect("the cut list was explained");
    assert_eq!(
        whole, cut,
        "#4487: the projection reads the same relations through the same indexes \
         whatever the archetype statistics:\nwhole list:\n{whole_plan}\ncut list:\n{cut_plan}"
    );
}

// ── a lookup by an ELEMENT value (#4437) ─────────────────────────────────────

/// The `person_identifier` CLUSTER archetype the lookup walks.
const PERSON_IDENTIFIER_CLUSTER: &str = "openEHR-DEMOGRAPHIC-CLUSTER.person_identifier.v2";

/// A partner's lookup of a person by an identifier value (#4437).
const PERSON_LOOKUP_AQL: &str = "SELECT p/uid/value, id/items[at0001]/value/type, \
     id/items[at0001]/value/issuer, id/items[at0001]/value/assigner \
     FROM PERSON p CONTAINS CLUSTER id[openEHR-DEMOGRAPHIC-CLUSTER.person_identifier.v2] \
     WHERE id/items[at0001]/value/id = $v";

/// The identifier of the `index`th seeded person.
fn person_identifier(index: u32) -> String {
    format!("MRN-{index:07}")
}

/// A PERSON carrying one `person_identifier` CLUSTER whose ELEMENT holds a
/// `DV_IDENTIFIER` with its issuer, assigner and type, the shape whose value
/// stays in the stored fragment (`crate::storage::slim` moves a bare id to
/// the typed columns and nothing wider).
fn person_with_identifier(index: u32) -> Value {
    json!({
        "_type": "PERSON",
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                "value": "openEHR-DEMOGRAPHIC-PERSON.person.v1" },
            "rm_version": "1.1.0" },
        "name": { "_type": "DV_TEXT", "value": format!("Person {index}") },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "archetype_node_id": "at0003",
            "name": { "_type": "DV_TEXT", "value": "legal name" },
            "details": {
                "_type": "ITEM_TREE",
                "archetype_node_id": "at0004",
                "name": { "_type": "DV_TEXT", "value": "structure" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0005",
                    "name": { "_type": "DV_TEXT", "value": "name" },
                    "value": { "_type": "DV_TEXT", "value": format!("Person {index}") }
                }]
            }
        }],
        "details": {
            "_type": "ITEM_TREE",
            "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "details" },
            "items": [{
                "_type": "CLUSTER",
                "archetype_node_id": PERSON_IDENTIFIER_CLUSTER,
                "archetype_details": { "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID", "value": PERSON_IDENTIFIER_CLUSTER },
                    "rm_version": "1.1.0" },
                "name": { "_type": "DV_TEXT", "value": "person identifier" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0001",
                    "name": { "_type": "DV_TEXT", "value": "identifier" },
                    "value": { "_type": "DV_IDENTIFIER", "issuer": "urn:issuer:hospital",
                        "assigner": "urn:issuer:hospital", "type": "MRN",
                        "id": person_identifier(index) }
                }]
            }]
        }
    })
}

/// The at-code of the one `DV_TEXT` ELEMENT of [`text_observation_composition`].
const TEXT_ITEM: &str = "at0004";

/// The path from the OBSERVATION to the text of that ELEMENT.
fn text_leaf() -> String {
    format!("o/data[at0001]/events[at0002]/data[at0003]/items[{TEXT_ITEM}]/value/value")
}

/// A COMPOSITION carrying one OBSERVATION whose one event holds one `DV_TEXT`
/// ELEMENT reading `text`, the clinical shape of a lookup by a value.
fn text_observation_composition(name: &str, text: &str) -> Value {
    let mut body = wide_observation_composition(name, 0.0);
    let items = json!([{
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "note" },
        "archetype_node_id": TEXT_ITEM,
        "value": { "_type": "DV_TEXT", "value": text }
    }]);
    *body
        .pointer_mut("/content/0/data/events/0/data/items")
        .expect("the observation fixture holds its items") = items;
    body
}

/// Asserts that the plan of a lookup by an ELEMENT value found its one row
/// through `idx_node_hot_value_search` and read no scan of the population.
fn assert_value_lookup(name: &str, plan: &Value, population: u32) {
    assert_lookup_through(name, plan, population, "idx_node_hot_value_search");
}

/// Asserts that the plan of a lookup by an ELEMENT value found its one row
/// through `index` and read no scan of the population.
pub(crate) fn assert_lookup_through(name: &str, plan: &Value, population: u32, index: &str) {
    let root = plan
        .get(0)
        .expect("EXPLAIN FORMAT JSON returns a one-element array");
    let returned = root
        .pointer("/Plan/Actual Rows")
        .and_then(Value::as_f64)
        .expect("the root plan node reports its rows");
    assert!(
        (returned - 1.0).abs() < f64::EPSILON,
        "{name} finds the one object carrying the value: {returned} rows"
    );
    let scans = scans(plan);
    assert!(
        scans
            .iter()
            .any(|scan| scan.index.as_deref() == Some(index)),
        "#4437: {name} enters through {index}:\n{}",
        render(&scans)
    );
    let population = f64::from(population);
    for scan in on(&scans, "node_hot") {
        assert!(
            scan.rows * scan.loops < population,
            "#4437: no node scan of {name} walks the {population} objects of the store, \
             {} read {} rows over {} loops:\n{}",
            scan.node_type,
            scan.rows,
            scan.loops,
            render(&scans)
        );
    }
    let buffers = root
        .pointer("/Plan/Shared Hit Blocks")
        .and_then(Value::as_f64)
        .expect("the root plan node reports its buffers");
    assert!(
        buffers < population,
        "#4437: {name} reads fewer buffers than the store holds objects ({buffers}):\n{}",
        render(&scans)
    );
}

/// What the condition on a restricted `EHR_STATUS` costs a query that compares
/// the subject, in a store that holds no restriction: a probe of an empty
/// index, one page for each EHR at most, and no row.
#[tokio::test]
async fn the_condition_on_a_restricted_status_probes_an_empty_index() {
    const EHRS: u32 = 20;
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    for index in 0..EHRS {
        let subject = ferroehr::service::ehr_index::types::SubjectRef::person(
            format!("0190b3a2-5a3e-7c1d-9e2f-{index:012}"),
            "patients",
        );
        crate::fixtures::create_ehr_subject(&svc, &subject).await;
    }
    analyze_as_autovacuum(&pool).await;

    let subject = "e/ehr_status/subject/external_ref/id/value";
    // A projection reads the status itself, whose head row states its restriction.
    let shown = aql_sql(&format!("SELECT {subject} FROM EHR e"), Vec::new());
    let mut heads = shown.sql.split(r#""vo_head""#).skip(1);
    assert!(
        heads.any(|head| head.contains(r#""restricted_at" IS NULL"#)),
        "a restricted status is left out: {}",
        shown.sql
    );
    let blocks = |plan: &Value| -> u64 {
        ["Shared Hit Blocks", "Shared Read Blocks"]
            .iter()
            .filter_map(|name| plan.pointer(&format!("/0/Plan/{name}")))
            .filter_map(Value::as_u64)
            .sum()
    };
    let aql = format!(
        "SELECT e/ehr_id/value FROM EHR e WHERE {subject} = '0190b3a2-5a3e-7c1d-9e2f-000000000003'"
    );
    let with = aql_sql(&aql, Vec::new());
    let start = with
        .sql
        .find("NOT EXISTS (SELECT FROM restriction")
        .expect("the condition is in the statement");
    let last = "status_head.kind = 'EHR_STATUS')";
    let end = with.sql[start..].find(last).expect("its end") + start + last.len();
    let mut without = aql_sql(&aql, Vec::new());
    without.sql = format!("{}true{}", &with.sql[..start], &with.sql[end..]).into();
    let with = explain_aql(&pool, with).await;
    let without = explain_aql(&pool, without).await;
    let read = scans(&with);
    let register = on(&read, "restriction");
    assert!(!register.is_empty(), "{aql}:\n{}", render(&read));
    for scan in register {
        assert_eq!(
            scan.index.as_deref(),
            Some("idx_restriction_in_force"),
            "{aql}:\n{}",
            render(&read)
        );
        assert!(scan.rows < f64::EPSILON, "{aql}:\n{}", render(&read));
    }
    let (before, after) = (blocks(&without), blocks(&with));
    println!("{aql}: {before} blocks without the condition, {after} with it");
    assert!(
        after <= before + u64::from(EHRS),
        "{aql}: {before} blocks without the condition, {after} with it:\n{}",
        render(&read)
    );
}

/// A lookup of a person by an identifier value reads the one person (#4437).
#[tokio::test]
async fn a_lookup_by_a_person_identifier_reads_the_one_person() {
    const PERSONS: u32 = 200;
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let svc = FerroEhrService::new(&pools);
    for index in 0..PERSONS {
        let body = person_with_identifier(index);
        svc.party_create(
            ferroehr::service::demographic::types::PartyKind::Person,
            WriteRequest::new(
                openehr_its::json::from_canonical_value(&body).expect("the fixture is a PERSON"),
            ),
        )
        .await
        .expect("create a person");
    }
    pools
        .party
        .execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seeded parties");

    let params = Params::default().with(
        "v",
        ParamValue::Str(person_identifier(PERSONS.div_euclid(2))),
    );
    for (name, limit) in [("the lookup", None), ("the lookup with a limit", Some(10))] {
        let prepared = aql_sql_with(PERSON_LOOKUP_AQL, &params, Vec::new(), limit);
        let plan = explain_aql(&pools.party, prepared).await;
        assert_value_lookup(name, &plan, PERSONS);
    }
}

/// The party classes the root lookup seeds, each with its kind.
const SEEDED_PARTIES: [(&str, ferroehr::service::demographic::types::PartyKind); 4] = [
    (
        "PERSON",
        ferroehr::service::demographic::types::PartyKind::Person,
    ),
    (
        "ORGANISATION",
        ferroehr::service::demographic::types::PartyKind::Organisation,
    ),
    (
        "GROUP",
        ferroehr::service::demographic::types::PartyKind::Group,
    ),
    (
        "AGENT",
        ferroehr::service::demographic::types::PartyKind::Agent,
    ),
];

/// [`person_with_identifier`] as a party of `class`.
fn party_with_identifier(class: &str, index: u32) -> Value {
    let mut body = person_with_identifier(index);
    let archetype = format!(
        "openEHR-DEMOGRAPHIC-{class}.{}.v1",
        class.to_ascii_lowercase()
    );
    body["_type"] = json!(class);
    body["archetype_node_id"] = json!(archetype);
    body["archetype_details"]["archetype_id"]["value"] = json!(archetype);
    body
}

/// A standalone `PARTY_RELATIONSHIP` from and to the PERSON `person`,
/// carrying the identifier of `index` in its `details`.
fn relationship_with_identifier(person: VoId, index: u32) -> Value {
    let archetype = "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.relationship.v1";
    let reference = json!({ "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
        "id": { "_type": "HIER_OBJECT_ID", "value": person.to_string() } });
    json!({
        "_type": "PARTY_RELATIONSHIP",
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0" },
        "name": { "_type": "DV_TEXT", "value": format!("Relationship {index}") },
        "details": person_with_identifier(index)["details"].clone(),
        "source": reference.clone(),
        "target": reference
    })
}

/// A lookup by an identifier value under each demographic root, concrete,
/// abstract and the standalone `PARTY_RELATIONSHIP`, reads the one object
/// through `idx_node_hot_value_search` (#5474), for an administrator and,
/// under the policy filter, for any other caller.
#[tokio::test]
async fn a_lookup_under_every_demographic_root_reads_the_one_object() {
    use ferroehr::aql::sql::readers::PolicyParties;
    const EACH: u32 = 50;
    const MIDDLE: u32 = 25;
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let svc = FerroEhrService::new(&pools);
    let mut index = 0;
    let mut anchor = None;
    for (class, kind) in SEEDED_PARTIES {
        for _ in 0..EACH {
            let created = svc
                .party_create(
                    kind,
                    WriteRequest::new(
                        openehr_its::json::from_canonical_value(&party_with_identifier(
                            class, index,
                        ))
                        .expect("the fixture is a party"),
                    ),
                )
                .await
                .expect("create a party");
            anchor.get_or_insert(crate::fixtures::written_vo(&created));
            index += 1;
        }
    }
    let person = anchor.expect("a PERSON was seeded");
    for _ in 0..EACH {
        svc.party_relationship_create(WriteRequest::new(
            openehr_its::json::from_canonical_value(&relationship_with_identifier(person, index))
                .expect("the fixture is a PARTY_RELATIONSHIP"),
        ))
        .await
        .expect("create a relationship");
        index += 1;
    }
    pools
        .party
        .execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seeded parties");

    // One object of each class sits in the middle of its class's numbers.
    for (class, wanted) in [
        ("GROUP", 2 * EACH + MIDDLE),
        ("AGENT", 3 * EACH + MIDDLE),
        ("ACTOR", 2 * EACH + MIDDLE),
        ("PARTY", MIDDLE),
        ("PARTY_RELATIONSHIP", 4 * EACH + MIDDLE),
    ] {
        let aql = format!(
            "SELECT p/uid/value, id/items[at0001]/value/type \
             FROM {class} p CONTAINS CLUSTER id[{PERSON_IDENTIFIER_CLUSTER}] \
             WHERE id/items[at0001]/value/id = $v"
        );
        let params = Params::default().with("v", ParamValue::Str(person_identifier(wanted)));
        for policy in [PolicyParties::Served, PolicyParties::Hidden] {
            for limit in [None, Some(10)] {
                let prepared = aql_sql_for(&aql, &params, (Vec::new(), limit), policy);
                let plan = explain_aql(&pools.party, prepared).await;
                assert_value_lookup(&format!("{class} ({policy:?}, {limit:?})"), &plan, index);
            }
        }
    }
}

/// A lookup of a composition by a text value reads the one composition
/// (#4437): the clinical store serves an equality on an ELEMENT value the
/// same way.
#[tokio::test]
async fn a_lookup_by_an_element_text_reads_the_one_composition() {
    const COMPOSITIONS: u32 = 400;
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    for index in 0..COMPOSITIONS {
        let ehr = crate::fixtures::create_ehr(&svc).await;
        let body =
            text_observation_composition(&format!("note {index}"), &format!("needle {index}"));
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("commit an observation");
    }
    pool.execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seeded corpus");

    let text = text_leaf();
    let aql = format!(
        "SELECT c/uid/value, {text} FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[{WIDE_ARCHETYPE}] WHERE {text} = $needle"
    );
    let params = Params::default().with(
        "needle",
        ParamValue::Str(format!("needle {}", COMPOSITIONS.div_euclid(2))),
    );
    for (name, limit) in [("the lookup", None), ("the lookup with a limit", Some(10))] {
        let prepared = aql_sql_with(&aql, &params, Vec::new(), limit);
        let plan = explain_aql(&pool, prepared).await;
        assert_value_lookup(name, &plan, COMPOSITIONS);
    }
}

// ── a lookup of an EHR by its subject (#4442) ────────────────────────────────

/// The `EHR_STATUS` of the `index`th seeded EHR: its subject is a `PARTY_REF`
/// to a PERSON by its uid, in the `local` namespace.
fn ehr_status_with_subject(index: u32) -> openehr_rm::prelude::EhrStatus {
    openehr_its::json::from_canonical_value(&json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": {
            "_type": "PARTY_SELF",
            "external_ref": {
                "_type": "PARTY_REF",
                "namespace": "local",
                "type": "PERSON",
                "id": { "_type": "HIER_OBJECT_ID", "value": subject_uid(index) }
            }
        },
        "is_queryable": true,
        "is_modifiable": true
    }))
    .expect("the EHR_STATUS fixture decodes")
}

/// The subject uid of the `index`th seeded EHR.
fn subject_uid(index: u32) -> String {
    format!("00000000-0000-4000-8000-{index:012}")
}

/// A lookup of an EHR by the subject of its `EHR_STATUS` enters through
/// `uq_ehr_subject` and reads no `EHR_STATUS` version (#4442).
#[tokio::test]
async fn an_ehr_lookup_by_subject_enters_through_the_subject_index() {
    const EHRS: u32 = 200;
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    for index in 0..EHRS {
        Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(ehr_status_with_subject(index)))))
            .await
            .map(|(id, _)| id)
            .expect("create an EHR with a subject");
    }
    pool.execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seeded EHRs");

    let params = Params::default()
        .with("u", ParamValue::Str(subject_uid(EHRS.div_euclid(2))))
        .with("n", ParamValue::Str("local".to_owned()));
    let prepared = aql_sql_with(
        "SELECT e/ehr_id/value FROM EHR e \
         WHERE e/ehr_status/subject/external_ref/id/value = $u \
         AND e/ehr_status/subject/external_ref/namespace = $n",
        &params,
        Vec::new(),
        None,
    );
    let plan = explain_aql(&pool, prepared).await;
    let root = plan
        .get(0)
        .expect("EXPLAIN FORMAT JSON returns a one-element array");
    let returned = root
        .pointer("/Plan/Actual Rows")
        .and_then(Value::as_f64)
        .expect("the root plan node reports its rows");
    assert!(
        (returned - 1.0).abs() < f64::EPSILON,
        "the lookup finds the one EHR of the subject: {returned} rows"
    );
    let scans = scans(&plan);
    assert!(
        scans
            .iter()
            .any(|scan| scan.index.as_deref() == Some("uq_ehr_subject")),
        "#4442: the lookup enters through the subject index:\n{}",
        render(&scans)
    );
    assert!(
        scans
            .iter()
            .all(|scan| !scan.relation.starts_with("version") && !scan.relation.starts_with("node")),
        "#4442: the lookup reads no EHR_STATUS version or node:\n{}",
        render(&scans)
    );
}

// ── the partitioned parents' statistics ─────────────────────────────────────

/// Analyze every partition and plain table of both stores and no partitioned
/// parent: the statistics autovacuum leaves, since "partitioned tables are not
/// processed by autovacuum" (`PostgreSQL` 19 docs § 24.1.3).
pub(crate) async fn analyze_as_autovacuum(pool: &PgPool) {
    let leaves: Vec<String> = sqlx::query_scalar(
        "SELECT format('%I.%I', n.nspname, c.relname) \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname IN ('clinical', 'party') AND c.relkind = 'r' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .expect("list the stores' tables");
    for leaf in leaves {
        pool.execute(sqlx::AssertSqlSafe(format!("ANALYZE {leaf}")))
            .await
            .expect("analyze one table as autovacuum would");
    }
}

/// The statements that read one object's versions by `vo_id` and join each
/// version row to its commit audit, under the names the failure reports.
const READS_BY_VO_ID: [(&str, &str); 2] = [
    ("the revision history", meta::ALL_VERSION_META_SQL),
    ("the current version read", read::READ_CURRENT_SQL),
];

/// A store whose partitioned `version` table still holds the statistics of
/// its seed, beside one four-version object committed since: the state in
/// which the storage bench's reads walked `pk_commit_audit` (#4438). Returns
/// that object.
async fn seed_stale_parent_statistics(svc: &FerroEhrService, pool: &PgPool) -> VoId {
    // The storage bench's seed, analyzed whole once seeded.
    let body = composition("parent statistics");
    let mut ehrs = Vec::new();
    for _ in 0..20 {
        ehrs.push(crate::fixtures::create_ehr(svc).await);
    }
    for index in 0..300 {
        let ehr = *ehrs.get(index % ehrs.len()).expect("the seed holds EHRs");
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("commit a single-version composition");
    }
    pool.execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seed");

    // The commits that follow, with the statistics autovacuum takes of them.
    let ehr = *ehrs.first().expect("the seed holds EHRs");
    for _ in 0..1000 {
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("commit a first version");
    }
    let mut head = svc
        .create_composition(ehr, uv(&body, "249", None))
        .await
        .expect("commit the read object's first version");
    for _ in 0..3 {
        head = svc
            .update_composition(ehr, head.vo_id, uv(&body, "251", None))
            .await
            .expect("supersede the read object");
    }
    // The shared parts of a deployment's many callers, analyzed as autovacuum
    // would once they were stored (#6395).
    pool.execute(
        "INSERT INTO commit_audit_shared (digest, system_id) \
         SELECT sha256(convert_to('caller ' || n, 'UTF8')), 'elsewhere' \
         FROM generate_series(1, 5000) n",
    )
    .await
    .expect("seed the other callers' shared parts");
    pool.execute("ANALYZE commit_audit_shared")
        .await
        .expect("give the planner statistics over the shared parts");
    analyze_as_autovacuum(pool).await;
    head.vo_id
}

/// The reads of [`READS_BY_VO_ID`] whose custom or generic plan for `vo`
/// reaches a commit audit's facts or its shared part other than by one probe
/// of its primary key, each with its plan.
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn reads_walking_the_commit_audit(pool: &PgPool, vo: VoId) -> Vec<String> {
    let mut walked = Vec::new();
    for (read, sql) in READS_BY_VO_ID {
        for mode in ["force_custom_plan", "force_generic_plan"] {
            let mut tx = pool.begin().await.expect("begin the explain transaction");
            tx.execute(sqlx::AssertSqlSafe(format!(
                "SET LOCAL plan_cache_mode = {mode}"
            )))
            .await
            .expect("set the plan cache mode");
            tx.execute(sqlx::AssertSqlSafe(format!(
                "PREPARE by_vo (uuid) AS {sql}"
            )))
            .await
            .expect("prepare the read");
            let plan: Value = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "{EXPLAIN}EXECUTE by_vo ('{}')",
                vo.0
            )))
            .fetch_one(&mut *tx)
            .await
            .expect("explain the read")
            .try_get(0)
            .expect("EXPLAIN FORMAT JSON returns one json column");
            // A prepared statement outlives the transaction it was made in.
            tx.execute("DEALLOCATE by_vo")
                .await
                .expect("drop the prepared read");
            tx.rollback().await.expect("roll the explain back");

            let scans = scans(&plan);
            let probed = [
                ("commit_audit_facts", "pk_commit_audit"),
                ("commit_audit_shared", "pk_commit_audit_shared"),
            ]
            .iter()
            .all(|(relation, key)| {
                let audits = on(&scans, relation);
                !audits.is_empty()
                    && audits
                        .iter()
                        .all(|scan| scan.index.as_deref() == Some(*key) && scan.rows <= 1.0)
            });
            if !probed {
                walked.push(format!("{read}, {mode}:\n{}", render(&scans)));
            }
        }
    }
    walked
}

/// A read by `vo_id` probes each version's commit audit by key once the
/// maintenance task has refreshed the parents' statistics (#4438, #4453).
#[tokio::test]
async fn a_read_by_vo_id_probes_each_commit_audit_by_key() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let vo = seed_stale_parent_statistics(&svc, &pool).await;
    ferroehr::db::parent_statistics::refresh_pools(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    )
    .await
    .expect("refresh the partitioned parents' statistics");

    let walked = reads_walking_the_commit_audit(&pool, vo).await;
    assert!(
        walked.is_empty(),
        "a read by vo_id reaches each version's commit audit by one primary-key \
         probe, never by a walk over the commit audit index:\n{}",
        walked.join("\n")
    );
}

/// A read by `vo_id` probes each version's commit audit by key while the
/// parents' statistics are stale, as they are between two refreshes (#4438).
#[tokio::test]
async fn a_read_by_vo_id_probes_each_commit_audit_by_key_over_stale_parent_statistics() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let vo = seed_stale_parent_statistics(&svc, &pool).await;

    let walked = reads_walking_the_commit_audit(&pool, vo).await;
    assert!(
        walked.is_empty(),
        "over stale parent statistics, a read by vo_id still reaches each version's \
         commit audit by one primary-key probe:\n{}",
        walked.join("\n")
    );
}

/// The population `CONTAINS` of the storage bench's `contains_exists` enters
/// through the archetype index once the parents carry statistics (#4453).
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn a_population_contains_enters_through_the_archetype_index() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));

    // The storage bench's seed: its two templates alternating over 20 EHRs.
    let vital_signs = ckm_example(&svc, "vital-signs").await;
    let gp_data_set = ckm_example(&svc, "gp-data-set").await;
    let mut ehrs = Vec::new();
    for _ in 0..20 {
        ehrs.push(crate::fixtures::create_ehr(&svc).await);
    }
    for index in 0..300_usize {
        let body = if index.div_euclid(ehrs.len()).is_multiple_of(2) {
            &vital_signs
        } else {
            &gp_data_set
        };
        svc.create_composition(ehrs[index % ehrs.len()], uv(body, "249", None))
            .await
            .expect("seed a composition");
    }
    analyze_as_autovacuum(&pool).await;
    ferroehr::db::parent_statistics::refresh_pools(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    )
    .await
    .expect("refresh the partitioned parents' statistics");

    let prepared = aql_sql(
        "SELECT count(c) FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]",
        Vec::new(),
    );
    let mut tx = pool.begin().await.expect("begin the explain transaction");
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("{EXPLAIN}{}", prepared.sql)),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the population CONTAINS");
    tx.rollback().await.expect("roll the explain back");

    let scans = scans(&plan);
    assert!(
        on(&scans, "node_hot")
            .iter()
            .any(|scan| scan.index.as_deref() == Some("idx_node_hot_ehr_entry")),
        "the population CONTAINS finds the OBSERVATIONs through \
         idx_node_hot_ehr_entry rather than every COMPOSITION's nodes:\n{}",
        render(&scans)
    );
}

/// The maintenance task analyzes the partitioned parents of both stores, which
/// autovacuum never does, from its first tick (#4453).
#[tokio::test]
async fn the_maintenance_task_analyzes_the_partitioned_parents() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let svc = FerroEhrService::new(&pools);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    for _ in 0..5 {
        svc.create_composition(ehr, uv(&composition("maintenance"), "249", None))
            .await
            .expect("commit a composition");
    }
    // `inherited` marks the statistics of a parent over all its partitions
    // (`PostgreSQL` 19 docs, `pg_stats`).
    let parent_stats = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM pg_stats \
             WHERE schemaname = 'clinical' AND tablename IN ('node', 'version') AND inherited",
        )
        .fetch_one(&pool)
        .await
        .expect("count the parents' statistics")
    };
    assert_eq!(
        parent_stats().await,
        0,
        "no ANALYZE has reached the parents"
    );

    let task = tokio::spawn(ferroehr::db::parent_statistics::scheduled(pools.clone()));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    while parent_stats().await == 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    task.abort();
    assert!(
        parent_stats().await > 0,
        "the maintenance task's first tick analyzed clinical.node and clinical.version"
    );

    let refreshed = ferroehr::db::parent_statistics::refresh_pools(&pools)
        .await
        .expect("refresh both stores");
    for parent in [
        "clinical.node",
        "clinical.version",
        "clinical.vo_attestation",
        "party.node",
        "party.version",
        "party.vo_attestation",
    ] {
        assert!(
            refreshed.analyzed.iter().any(|table| table == parent),
            "{parent} is analyzed: {refreshed:?}"
        );
    }
    assert!(refreshed.refused.is_empty(), "{refreshed:?}");
}

/// Each serving role may analyze its store's partitioned parents and `ehr`,
/// so the maintenance task works under the role split (#4453).
#[tokio::test]
async fn the_serving_roles_may_analyze_the_partitioned_parents() {
    let db = testkit::db().await.expect("testkit database");
    for (store, role, tables) in [
        (
            ferroehr::db::domain::Domain::Clinical,
            "ferroehr_clinical",
            &[
                "clinical.ehr",
                "clinical.node",
                "clinical.version",
                "clinical.vo_attestation",
            ][..],
        ),
        (
            ferroehr::db::domain::Domain::Party,
            "ferroehr_party",
            &["party.node", "party.version", "party.vo_attestation"][..],
        ),
    ] {
        let dsn = crate::fixtures::dsn_as(&db, &format!("{role}_stats"), role).await;
        let pool = PgPool::connect(&dsn)
            .await
            .expect("connect as the serving role");
        for table in tables {
            let allowed: bool = sqlx::query_scalar("SELECT has_table_privilege($1, 'MAINTAIN')")
                .bind(*table)
                .fetch_one(&pool)
                .await
                .expect("read the role's privilege");
            assert!(allowed, "{role} holds MAINTAIN on {table}");
            pool.execute(sqlx::AssertSqlSafe(format!("ANALYZE ONLY {table}")))
                .await
                .expect("the serving role analyzes the table");
        }
        let refreshed = ferroehr::db::parent_statistics::refresh_store(&pool, store)
            .await
            .expect("refresh the store as its serving role");
        assert!(
            refreshed.refused.is_empty() && refreshed.analyzed.len() >= 3,
            "{role}: {refreshed:?}"
        );
        pool.close().await;
    }
}

/// An ordered query pinned to one EHR by its WHERE clause streams (#5076)
/// and enters through that EHR's rows of the contained archetype's type in
/// `idx_node_hot_ehr_entry`: each version is read by its key, and each object's
/// nodes by key (#7543).
#[tokio::test]
async fn an_ordered_query_pinned_to_one_ehr_enters_through_its_typed_rows() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let example = ckm_example(&svc, "generic-lab-test-result").await;
    let mut ehrs = Vec::new();
    for _ in 0..4 {
        let ehr = crate::fixtures::create_ehr(&svc).await;
        for _ in 0..3 {
            svc.create_composition(ehr, uv(&example, "249", None))
                .await
                .expect("commit a lab result");
        }
        ehrs.push(ehr);
    }
    pool.execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seeded corpus");

    let pinned = ehrs.first().copied().expect("a seeded EHR");
    let params = Params::default().with("ehr", ParamValue::Str(pinned.0.to_string()));
    let prepared = aql_sql_with(
        "SELECT o/data[at0001]/events[at0002]/time/value, a/items[at0001]/value \
         FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.laboratory_test_result.v1] \
         CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1] \
         WHERE e/ehr_id/value = $ehr \
         ORDER BY o/data[at0001]/events[at0002]/time/value DESC",
        &params,
        Vec::new(),
        Some(501),
    );
    let plan = explain_aql(&pool, prepared).await;
    let scans = scans(&crate::served_q::query_plan(&plan));
    let spine = on(&scans, "version_hot");
    assert!(
        !spine.is_empty()
            && spine
                .iter()
                .all(|scan| scan.index.as_deref() == Some("version_hot_pkey")),
        "#7543: each version is read by its key:\n{}",
        render(&scans)
    );
    let nodes = on(&scans, "node_hot");
    let (entry, bindings): (Vec<&&Scan>, Vec<&&Scan>) = nodes
        .iter()
        .partition(|scan| scan.index.as_deref() == Some("idx_node_hot_ehr_entry"));
    assert!(
        entry.len() == 1
            && !bindings.is_empty()
            && bindings
                .iter()
                .all(|scan| scan.index.as_deref() == Some("node_hot_pkey")),
        "#7543: the EHR's typed rows lead, and every node binding reads its object's rows \
         by key:\n{}",
        render(&scans)
    );
}

/// The facts of the versions an AQL statement served, read in that statement
/// for its access record (#6839), read the hot partitions alone, each row by
/// key, under the corpus statistics: no sequential scan, no cold partition,
/// no version scan bound by its tier alone, and the origin set capped at
/// the record cap.
#[tokio::test]
async fn the_served_facts_read_each_hot_row_by_key() {
    use ferroehr::versioning::origins::RECORD_CAP;
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let seeded = seed(&svc, &pool).await;
    pool.execute("ANALYZE")
        .await
        .expect("give the planner statistics over the seeded corpus");

    let params = Params::default().with("ehr", ParamValue::Str(seeded.ehr.0.to_string()));
    for (what, prepared) in [
        (
            "single-EHR AQL",
            aql_sql_with(
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr",
                &params,
                Vec::new(),
                None,
            ),
        ),
        ("stored query run", aql_sql(CONTAINS_AQL, vec![seeded.ehr])),
        (
            "ordered page",
            aql_sql_limited(
                "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c ORDER BY c/uid/value DESC",
                Vec::new(),
                Some(5),
            ),
        ),
        (
            "whole objects",
            aql_sql(
                "SELECT c FROM EHR e CONTAINS COMPOSITION c",
                vec![seeded.ehr],
            ),
        ),
    ] {
        assert!(
            prepared.layout.served_facts,
            "{what} selects its served facts"
        );
        assert!(
            prepared
                .sql
                .contains(&format!("ORDER BY o.origin LIMIT {RECORD_CAP})")),
            "{what} caps the origin set at the record cap"
        );
        let plan = explain_aql(&pool, prepared).await;
        let scans = scans(&crate::served_q::beside_query(&plan));
        assert!(!scans.is_empty(), "{what} reads its facts:\n{plan:#}");
        for scan in &scans {
            assert!(
                [
                    "version_hot",
                    "node_hot",
                    "policy_revision",
                    "definition_revision"
                ]
                .contains(&scan.relation.as_str()),
                "{what}: the facts read the hot partitions and the revisions alone:\n{}",
                render(&scans)
            );
            assert!(
                scan.node_type != "Seq Scan" && scan.index.is_some(),
                "{what}: the facts read through an index:\n{}",
                render(&scans)
            );
            let cond = scan.index_cond.as_deref().unwrap_or_default();
            let keyed = match scan.relation.as_str() {
                "version_hot" => cond.contains("vo_id = ") && cond.contains("sys_version = "),
                "node_hot" => cond.contains("vo_id = ") && cond.contains("num = 0"),
                _ => true,
            };
            assert!(
                keyed,
                "{what}: the facts read each served version and root node by key:\n{}",
                render(&scans)
            );
        }
    }
}
