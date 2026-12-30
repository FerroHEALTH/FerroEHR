// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A range on a value beside a source that names an archetype: when the
//! statement enters by it, and that it then answers the rows it answered before
//! (`ferroehr::aql::sql::range`, #8473).
//!
//! An at-code is shared by every archetype, so the range may keep more rows than
//! the archetype has (#7554). A look at the store decides, bounded by the
//! archetype's own rows. The tests hold which statements take one, what it
//! decides, that the entered statement answers what the unentered one does, and
//! that nothing in either plan holds more than `work_mem` allows. AQL QUERY
//! master03 §Containment and §Comparison operators govern the answers; no
//! openEHR spec governs access paths: our own design.

use ferroehr::access_eval::condition::AccessCondition;
use ferroehr::aql::exec::few_beside;
use ferroehr::aql::ir::{Params, QueryIr};
use ferroehr::aql::sql::range::{Estimate, build_entered, looks};
use ferroehr::aql::sql::{PreparedQuery, SqlCtx};
use ferroehr::service::FerroEhrService;
use sea_query_sqlx::SqlxValues;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::aql_range_anchor::{date_time, event_holding, timed_composition};
use crate::fixtures::{create_ehr, uv};
use crate::storage_plans::{
    EXPLAIN, analyze_as_autovacuum, planned, render, scans, wide_leaf, wide_observation_composition,
};

/// The magnitude of the one ELEMENT of an event under the OBSERVATION `o`.
pub(crate) const MAGNITUDE: &str =
    "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude";
/// The time of an event under the OBSERVATION `o`.
const TIME: &str = "o/data[at0001]/events[at0002]/time/value";
/// The archetype the queries name, the one [`timed_composition`] commits.
pub(crate) const NAMED: &str = "openEHR-EHR-OBSERVATION.timed.v1";
/// An archetype that shares its at-codes.
pub(crate) const OTHER: &str = "openEHR-EHR-OBSERVATION.untimed.v1";
/// A specialisation of [`NAMED`].
const SPECIAL: &str = "openEHR-EHR-OBSERVATION.timed-late.v1";
/// The archetype of a CLUSTER in a slot.
const PART: &str = "openEHR-EHR-CLUSTER.part.v1";

/// `aql` over the population, planned: with the entry a look finds for it, if
/// any, and without.
pub(crate) struct Statements {
    ir: QueryIr,
    ctx: SqlCtx,
}

impl Statements {
    /// The statements of `aql`.
    pub(crate) fn of(aql: &str) -> Self {
        let (ir, ctx) = planned(aql, &Params::default(), Vec::new(), Some(1000));
        Self { ir, ctx }
    }

    /// The same statements for a caller `access` holds.
    pub(crate) fn under(mut self, access: AccessCondition) -> Self {
        self.ctx.ehr_access = access;
        self
    }

    /// How many looks are taken before the statement.
    pub(crate) fn looks(&self) -> usize {
        looks(&self.ir, &Params::default(), &self.ctx)
            .expect("the looks lower to SQL")
            .len()
    }

    /// The statements a look at `pool` runs, each its text and its values.
    pub(crate) async fn looked(&self, pool: &PgPool) -> Vec<(String, SqlxValues)> {
        let mut run = Vec::new();
        for look in looks(&self.ir, &Params::default(), &self.ctx).expect("the looks lower to SQL")
        {
            let (sql, values) = look.estimate();
            let sqlx::types::Json(estimate): sqlx::types::Json<Estimate> =
                sqlx::query_scalar_with(sqlx::AssertSqlSafe(sql), values)
                    .persistent(false)
                    .fetch_one(pool)
                    .await
                    .expect("the planner estimates both sides");
            let Some((sql, values)) = look.few(&estimate) else {
                continue;
            };
            run.push((sql.clone(), values.clone()));
            let kept: Option<i64> = sqlx::query_scalar_with(sqlx::AssertSqlSafe(sql), values)
                .persistent(false)
                .fetch_one(pool)
                .await
                .expect("the look counts the range");
            run.extend(kept.and_then(|kept| look.outweighed(kept.unsigned_abs())));
        }
        run
    }

    /// The statement entered by the archetype.
    pub(crate) fn by_archetype(&self) -> PreparedQuery {
        ferroehr::aql::sql::build(&self.ir, &Params::default(), &self.ctx)
            .expect("the AQL lowers to SQL")
    }

    /// The statement entered by its first range, whatever a look says of it.
    pub(crate) fn by_value(&self) -> PreparedQuery {
        let look = looks(&self.ir, &Params::default(), &self.ctx)
            .expect("the looks lower to SQL")
            .into_iter()
            .next()
            .expect("the statement takes a look");
        build_entered(&self.ir, &Params::default(), &self.ctx, look.leaf)
            .expect("the entered AQL lowers to SQL")
    }

    /// Whether the executor enters the statement by a range over `pool`.
    pub(crate) async fn entered(&self, pool: &PgPool) -> bool {
        few_beside(pool, &self.ir, &Params::default(), &self.ctx)
            .await
            .expect("the look runs")
            .is_some()
    }
}

/// `EXPLAIN (ANALYZE, BUFFERS)` of a statement under the server's own planner
/// settings.
pub(crate) async fn explained(pool: &PgPool, sql: &str, values: SqlxValues) -> Value {
    sqlx::query_scalar_with(sqlx::AssertSqlSafe(format!("{EXPLAIN}{sql}")), values)
        .persistent(false)
        .fetch_one(pool)
        .await
        .expect("explain the statement")
}

/// The projected columns of every row `prepared` returns, sorted.
pub(crate) async fn answers(pool: &PgPool, prepared: PreparedQuery) -> Vec<String> {
    let columns: Vec<String> = prepared
        .layout
        .columns
        .iter()
        .flat_map(|column| column.sql_cols.iter().map(|name| format!("q.\"{name}\"")))
        .collect();
    assert!(!columns.is_empty(), "the statement projects a column");
    let sql = format!(
        "SELECT concat_ws('|', {}) FROM ({}) q ORDER BY 1",
        columns.join(", "),
        prepared.sql
    );
    sqlx::query_scalar_with(sqlx::AssertSqlSafe(sql), prepared.values)
        .fetch_all(pool)
        .await
        .expect("run the statement")
}

/// The memory a plan node may hold: `work_mem` times `hash_mem_multiplier` in
/// kB, twice over, since a hashed aggregate notices its limit after it passed it.
const HELD_KB: f64 = 16_384.0;

/// Asserts that no node of `plan` may outgrow `work_mem`: every sort, hash join
/// and hashed aggregate writes to disk past it (PostgreSQL 18, "Resource
/// Consumption", `work_mem`), and a set operation, whose hash table does not
/// (`nodeSetOp.c`), is not in the plan.
pub(crate) fn assert_memory_bounded(what: &str, plan: &Value) {
    fn walk(what: &str, node: &Value) {
        assert_ne!(
            node.get("Node Type").and_then(Value::as_str),
            Some("SetOp"),
            "{what}: a set operation holds its rows whatever work_mem says"
        );
        for member in ["Peak Memory Usage", "Sort Space Used"] {
            let on_disk = node.get("Sort Space Type").and_then(Value::as_str) == Some("Disk");
            let held = node.get(member).and_then(Value::as_f64).unwrap_or(0.0);
            assert!(
                on_disk || held <= HELD_KB,
                "{what}: {held} kB held by {node:#}"
            );
        }
        for child in node
            .get("Plans")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            walk(what, child);
        }
    }
    walk(what, &plan[0]["Plan"]);
}

/// A look is taken for each range on an at-code beside an archetype of a statement
/// that reads every match, and for none where another entry may read less or the statement
/// may stop at its LIMIT.
#[test]
fn a_look_is_taken_where_every_match_is_read() {
    let over = format!("{MAGNITUDE} > 7");
    let from = format!("FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{NAMED}]");
    let start = "c/context/start_time/value";
    let units = MAGNITUDE.replace("/magnitude", "/units");
    let value = MAGNITUDE.replace("/magnitude", "/value");
    let kept = "COUNT(o)";
    for (select, filter, order, looked) in [
        (kept, over.clone(), String::new(), 1),
        (kept, format!("{MAGNITUDE} = 7"), String::new(), 1),
        (
            kept,
            format!("{MAGNITUDE} matches {{7, 8}}"),
            String::new(),
            1,
        ),
        (
            kept,
            format!("{over} AND {MAGNITUDE} < 9"),
            String::new(),
            1,
        ),
        (
            kept,
            format!("{over} AND {TIME} > '2026-01-01'"),
            String::new(),
            2,
        ),
        (
            "c/uid/value",
            over.clone(),
            format!("ORDER BY {MAGNITUDE}"),
            1,
        ),
        (
            "DISTINCT c/uid/value",
            over.clone(),
            format!("ORDER BY {start}"),
            1,
        ),
        ("c/uid/value", over.clone(), format!("ORDER BY {start}"), 0),
        ("c/uid/value", over.clone(), String::new(), 0),
        (kept, format!("{MAGNITUDE} != 7"), String::new(), 0),
        (kept, format!("{over} OR {over}"), String::new(), 0),
        (kept, format!("NOT {over}"), String::new(), 0),
        (
            kept,
            format!("{over} AND {start} > '2026'"),
            String::new(),
            0,
        ),
        // The units of the same value are tested on the row the range finds.
        (
            kept,
            format!("{over} AND {units} = 'kPa'"),
            String::new(),
            1,
        ),
        (
            kept,
            format!("{units} matches {{'kPa', 'mm[Hg]'}} AND {over}"),
            String::new(),
            1,
        ),
        // The units of another node, and units alone, are an entry of their own.
        (
            kept,
            format!("{over} AND {} = 'kPa'", units.replace("at0004", "at0005")),
            String::new(),
            0,
        ),
        (kept, format!("{units} = 'kPa'"), String::new(), 0),
        // No range index holds the values of a step without an at-code together.
        (
            kept,
            over.replace("items[at0004]", "items"),
            String::new(),
            0,
        ),
        (
            kept,
            over.replace("at0004", "at0004, 'note'"),
            String::new(),
            1,
        ),
        // An equality of texts is no range.
        (
            kept,
            format!("{value} matches {{'10:30', 'x'}}"),
            String::new(),
            0,
        ),
        // Beside an archetype a text that may be a time is no entry, so the range may be.
        (
            kept,
            format!("{over} AND {value} = '10:30'"),
            String::new(),
            1,
        ),
        (
            kept,
            format!("{over} AND e/ehr_id/value = '7d44b88c-4199-4bad-97dc-d78268e01398'"),
            String::new(),
            0,
        ),
    ] {
        let aql = format!("SELECT {select} {from} WHERE {filter} {order}");
        assert_eq!(Statements::of(&aql).looks(), looked, "{aql}");
    }
    for from in [
        "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o".to_owned(),
        format!(
            "FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c \
             CONTAINS OBSERVATION o[{NAMED}]"
        ),
    ] {
        let aql = format!("SELECT COUNT(o) {from} WHERE {over}");
        assert_eq!(Statements::of(&aql).looks(), 0, "{aql}");
    }
    let one_ehr = vec![ferroehr::ids::EhrId(uuid::Uuid::nil())];
    let (ir, ctx) = planned(
        &format!("SELECT COUNT(o) {from} WHERE {over}"),
        &Params::default(),
        one_ehr,
        None,
    );
    let taken = looks(&ir, &Params::default(), &ctx).expect("the looks lower to SQL");
    assert!(taken.is_empty(), "a count over one EHR takes no look");
}

/// The `DV_QUANTITY` of `magnitude`.
pub(crate) fn quantity(magnitude: i32) -> Value {
    json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "mm[Hg]" })
}

/// An OBSERVATION of `archetype` with one event that holds `magnitude`, and in
/// a CLUSTER of [`PART`] beside it `part`.
pub(crate) fn entry(archetype: &str, magnitude: i32, part: Option<i32>) -> Value {
    let mut body = timed_composition(
        "one entry",
        &date_time("2026-03-01T10:00:00Z", false),
        &[event_holding(
            "2026-03-01T10:00:00Z",
            false,
            false,
            &quantity(magnitude),
        )],
    );
    let mut entry = body
        .pointer_mut("/content/0")
        .expect("the composition holds one OBSERVATION")
        .take();
    entry["archetype_node_id"] = json!(archetype);
    entry["archetype_details"]["archetype_id"]["value"] = json!(archetype);
    if let Some(part) = part {
        entry
            .pointer_mut("/data/events/0/data/items")
            .and_then(Value::as_array_mut)
            .expect("the event holds a list of items")
            .push(json!({
                "_type": "CLUSTER",
                "name": { "_type": "DV_TEXT", "value": "Part" },
                "archetype_node_id": PART,
                "archetype_details": {
                    "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID", "value": PART },
                    "rm_version": "1.1.0"
                },
                "items": [{
                    "_type": "ELEMENT",
                    "name": { "_type": "DV_TEXT", "value": "part" },
                    "archetype_node_id": "at0004",
                    "value": quantity(part)
                }]
            }));
    }
    entry
}

/// The entry changes no row where another entry of the same composition holds
/// the value, the archetype is specialised, the source sits in a slot, the FROM
/// has an `OR`, or a list names `NULL`.
#[tokio::test]
async fn an_entered_statement_answers_the_rows_the_unentered_one_does() {
    let (db, svc) = crate::fixtures::service().await;
    let pool = db.pool();
    let ehr = create_ehr(&svc).await;
    let mut committed = Vec::new();
    for content in [
        // Only the other archetype's entry is above 100.
        vec![entry(NAMED, 7, None), entry(OTHER, 200, None)],
        // Only the named archetype's is.
        vec![entry(NAMED, 200, None), entry(OTHER, 7, None)],
        // Two entries of the archetype, both above 100.
        vec![entry(NAMED, 200, None), entry(NAMED, 300, None)],
        vec![entry(SPECIAL, 200, None)],
        // The part alone, the entry alone.
        vec![entry(NAMED, 7, Some(200))],
        vec![entry(NAMED, 200, Some(7))],
        vec![entry(OTHER, 200, Some(200))],
    ] {
        let mut body = timed_composition("cases", &date_time("2026-03-01T10:00:00Z", false), &[]);
        body["content"] = Value::Array(content);
        let case = svc
            .create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("commit a case");
        committed.push(case.vo_id.0);
    }

    let named = format!("OBSERVATION o[{NAMED}]");
    let special = format!("OBSERVATION o[{SPECIAL}]");
    let slot = format!("OBSERVATION x[{NAMED}] CONTAINS CLUSTER o[{PART}]");
    let either = format!("({named} OR EVALUATION v)");
    let part = "o/items[at0004]/value/magnitude";
    for (source, leaf, filter, entries) in [
        // Two entries in one composition, two of one archetype, a specialisation.
        (&named, MAGNITUDE, format!("{MAGNITUDE} > 100"), 5),
        (&named, MAGNITUDE, format!("{MAGNITUDE} = 200"), 4),
        (
            &named,
            MAGNITUDE,
            format!("{MAGNITUDE} > 100 AND {MAGNITUDE} < 250"),
            4,
        ),
        (&named, MAGNITUDE, format!("{MAGNITUDE} > 0"), 7),
        (&special, MAGNITUDE, format!("{MAGNITUDE} > 100"), 1),
        // A CLUSTER in a slot of the archetype.
        (&slot, part, format!("{part} > 100"), 1),
        (&either, MAGNITUDE, format!("{MAGNITUDE} > 100"), 5),
        (
            &named,
            MAGNITUDE,
            format!("{MAGNITUDE} matches {{200, NULL}}"),
            4,
        ),
        (
            &named,
            MAGNITUDE,
            format!("{MAGNITUDE} matches {{NULL}}"),
            0,
        ),
    ] {
        let from = format!("FROM EHR e CONTAINS COMPOSITION c CONTAINS {source}");
        for (select, order) in [
            ("COUNT(o)", String::new()),
            ("COUNT(DISTINCT c/uid/value)", String::new()),
            ("c/uid/value", format!(" ORDER BY {leaf}")),
        ] {
            let aql = format!("SELECT {select} {from} WHERE {filter}{order}");
            let statements = Statements::of(&aql);
            let plain = answers(&pool, statements.by_archetype()).await;
            assert_eq!(
                answers(&pool, statements.by_value()).await,
                plain,
                "{aql}: the entry changes no row"
            );
            if select == "COUNT(o)" {
                assert_eq!(plain, [entries.to_string()], "{aql}");
            }
        }
    }

    // A look counts index rows whoever may read them, and the entered statement
    // keeps every gate: a restricted composition and a template not read.
    let mut statements = Statements::of(&format!(
        "SELECT COUNT(o) FROM EHR e CONTAINS COMPOSITION c CONTAINS {named} \
         WHERE {MAGNITUDE} > 100"
    ));
    sqlx::query("UPDATE clinical.vo_head SET restricted_at = now() WHERE vo_id = $1")
        .bind(committed[1])
        .execute(&pool)
        .await
        .expect("restrict a composition");
    let none = ferroehr::aql::sql::composition_reads::CompositionReads::of_patterns(["unread.v1"]);
    for (gate, entries) in [("a restriction", "4"), ("a scope", "0")] {
        assert_eq!(
            answers(&pool, statements.by_archetype()).await,
            [entries],
            "{gate}, entered by the archetype"
        );
        assert_eq!(
            answers(&pool, statements.by_value()).await,
            [entries],
            "{gate}, entered by the value"
        );
        statements.ctx.composition_reads = none.clone();
    }
}

/// The look enters by the range that keeps few rows and by the archetype
/// otherwise, also where the range is broad only through another archetype's
/// rows, and no plan holds rows past `work_mem`.
#[tokio::test]
async fn a_look_enters_by_the_range_only_where_it_keeps_few_rows() {
    const COMPOSITIONS: u32 = 600;
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = create_ehr(&svc).await;
    // One reading in six is of the named archetype, from 0 to 99, and the others,
    // under the same at-codes, from 100 on.
    let archetype = "openEHR-EHR-OBSERVATION.scarce.v1";
    for index in 0..COMPOSITIONS {
        let scarce = index % 6 == 0;
        let magnitude = f64::from(if scarce {
            index.div_euclid(6)
        } else {
            100 + index
        });
        let mut body = wide_observation_composition(&format!("reading {index}"), magnitude);
        if scarce {
            let entry = &mut body["content"][0];
            entry["archetype_node_id"] = json!(archetype);
            entry["archetype_details"]["archetype_id"]["value"] = json!(archetype);
        }
        svc.create_composition(ehr, uv(&body, "249", None))
            .await
            .expect("seed a reading");
    }
    analyze_as_autovacuum(&pool).await;
    ferroehr::db::parent_statistics::refresh_pools(
        &ferroehr::db::domain::DomainPools::from_shared(&pool),
    )
    .await
    .expect("refresh the partitioned parents' statistics");

    let leaf = wide_leaf("at0004");
    for (what, filter, kept, entered) in [
        ("five values", format!("{leaf} < 5"), 5, true),
        ("a fifth", format!("{leaf} < 20"), 20, true),
        ("a third", format!("{leaf} < 33"), 33, false),
        ("half", format!("{leaf} < 50"), 50, false),
        // Every reading, of the archetype and of the others.
        ("every value", format!("{leaf} >= 0"), 100, false),
        // Five of the archetype, and every reading of the others.
        (
            "another archetype's values",
            format!("{leaf} >= 95"),
            5,
            false,
        ),
    ] {
        for (select, order, rows) in [
            ("COUNT(DISTINCT c/uid/value)", String::new(), 1),
            ("c/uid/value", format!(" ORDER BY {leaf} DESC"), kept),
        ] {
            let aql = format!(
                "SELECT {select} FROM EHR e CONTAINS COMPOSITION c \
                 CONTAINS OBSERVATION o[{archetype}] WHERE {filter}{order}"
            );
            let statements = Statements::of(&aql);
            assert_eq!(statements.entered(&pool).await, entered, "{what}: {aql}");
            for (sql, values) in statements.looked(&pool).await {
                assert_memory_bounded(what, &explained(&pool, &sql, values).await);
            }
            let by_archetype = answers(&pool, statements.by_archetype()).await;
            assert_eq!(by_archetype.len(), rows, "{what}: {aql}");
            assert_eq!(
                answers(&pool, statements.by_value()).await,
                by_archetype,
                "{what}: {aql}"
            );
            let run = statements.by_value();
            let plan = explained(&pool, &run.sql, run.values).await;
            assert_memory_bounded(what, &plan);
            if entered {
                let read = scans(&plan);
                assert!(
                    read.iter()
                        .any(|scan| scan.index.as_deref() == Some("idx_node_hot_value_magnitude")),
                    "{what}: {aql} enters by the value:\n{}",
                    render(&read)
                );
            }
        }
    }
}
