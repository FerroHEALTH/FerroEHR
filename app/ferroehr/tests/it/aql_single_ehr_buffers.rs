// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shared buffers a single-EHR query of cdr-benchmark's shape reads, and
//! the rows a sorted page answers with its projection bound after the page
//! (#7543).
//!
//! The six queries are the single-EHR section of cdr-benchmark v0.24.0 (a
//! patient's compositions newest first, the latest blood pressures, the
//! temperature trend, the problem list, the latest of one more observation
//! and the composition count), each pinned to one EHR by its own predicate,
//! over the vendored CKM examples: one EHR holds as many compositions as a
//! benchmark EHR, a third of them updated, beside other EHRs of the same
//! content. Each query runs through the service as a request runs it, past the
//! executions after which its prepared statement may take its generic plan,
//! and the buffers its AQL statement reads are held to a ceiling; the store's
//! page layout moves a count by up to a tenth from one seed to the next. No
//! openEHR spec governs the cost of a query: our own design.

use std::fmt::Write as _;

use serde_json::Value;
use sqlx::PgPool;

use ferroehr::aql::ir::Params;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{ckm_example, uv};
use crate::storage_plans::aql_sql_with;

/// The CKM examples the store holds, cycled over each EHR's compositions:
/// about as many entries a composition as the benchmark's templates carry.
const TEMPLATES: [&str; 8] = [
    "vital-signs",
    "gp-data-set",
    "generic-lab-test-result",
    "bc-breast-cancer-report",
    "eprescription-fhir",
    "ereferral",
    "medicines-list",
    "problem-list",
];

/// The EHRs of the store.
const EHRS: usize = 6;

/// The compositions of each EHR: a benchmark EHR's, about 90.
const COMPOSITIONS: usize = 90;

/// One query of the single-EHR section: its name, its AQL with the EHR as
/// `$ehr_uid`, its `fetch`, and the most shared buffers it may read.
struct Shape {
    name: &'static str,
    aql: &'static str,
    fetch: Option<i64>,
    ceiling: u64,
}

// NOTE: our own design (#7543), each ceiling is the figure measured on this store plus 15%.
const SHAPES: [Shape; 6] = [
    Shape {
        name: "chart",
        aql: "SELECT c/uid/value, c/name/value, c/archetype_details/template_id/value, \
              c/context/start_time/value \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              ORDER BY c/context/start_time/value DESC",
        fetch: Some(20),
        ceiling: 336,
    },
    Shape {
        name: "latest blood pressure",
        aql: "SELECT o/data[at0001]/events[at0006]/time/value, \
              o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude, \
              o/data[at0001]/events[at0006]/data[at0003]/items[at0005]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] \
              ORDER BY o/data[at0001]/events[at0006]/time/value DESC",
        fetch: Some(5),
        ceiling: 388,
    },
    Shape {
        name: "temperature trend",
        aql: "SELECT o/data[at0002]/events[at0003]/time/value, \
              o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.body_temperature.v2] \
              ORDER BY o/data[at0002]/events[at0003]/time/value DESC",
        fetch: Some(50),
        ceiling: 380,
    },
    Shape {
        name: "problem list",
        aql: "SELECT c/uid/value, ev/data[at0001]/items[at0002]/value/value, \
              c/context/start_time/value \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS EVALUATION ev[openEHR-EHR-EVALUATION.problem_diagnosis.v1] \
              ORDER BY c/context/start_time/value DESC",
        fetch: Some(50),
        ceiling: 409,
    },
    Shape {
        name: "latest pulse",
        aql: "SELECT o/data[at0002]/events[at0003]/time/value, \
              o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.pulse.v2] \
              ORDER BY o/data[at0002]/events[at0003]/time/value DESC",
        fetch: Some(1),
        ceiling: 325,
    },
    Shape {
        name: "count",
        aql: "SELECT count(c) FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c",
        fetch: None,
        ceiling: 114,
    },
];

/// The store: [`EHRS`] EHRs of [`COMPOSITIONS`] compositions each, every
/// third updated, analyzed; returns the first EHR.
pub(crate) async fn seeded(svc: &FerroEhrService, pool: &PgPool) -> EhrId {
    let mut bodies = Vec::with_capacity(TEMPLATES.len());
    for template in TEMPLATES {
        bodies.push(ckm_example(svc, template).await);
    }
    let mut ehrs = Vec::with_capacity(EHRS);
    for _ in 0..EHRS {
        let ehr = crate::fixtures::create_ehr(svc).await;
        for (index, body) in bodies.iter().cycle().take(COMPOSITIONS).enumerate() {
            let body = &started(body, index);
            let created = svc
                .create_composition(ehr, uv(body, "249", None))
                .await
                .expect("commit a composition");
            if index.is_multiple_of(3) {
                let tip = created.version_uid();
                svc.update_composition(ehr, created.vo_id, uv(body, "251", Some(&tip)))
                    .await
                    .expect("update the composition");
            }
        }
        ehrs.push(ehr);
    }
    settle(pool).await;
    ehrs.first().copied().expect("a seeded EHR")
}

/// Settles the store a query is measured over: the clinical relations
/// rewritten compactly, so their size does not depend on how far the seed's
/// in-place updates could be pruned while it ran, then every page vacuumed,
/// so the visibility map is set and no hint bit is left for a measured read
/// to write, and the statistics analyzed, so each run plans on the same
/// figures (#7579).
async fn settle(pool: &PgPool) {
    sqlx::raw_sql("VACUUM (FULL) clinical.version_hot")
        .execute(pool)
        .await
        .expect("the store is rewritten");
    sqlx::raw_sql(
        "VACUUM (ANALYZE) clinical.version_hot, clinical.vo_head, clinical.node_hot, \
         clinical.ehr",
    )
    .execute(pool)
    .await
    .expect("the store settles");
    crate::storage_plans::analyze_as_autovacuum(pool).await;
}

/// `body` started at its own minute, the `index`th of the day, when it has a
/// context: a sort by the start time then has no ties between compositions.
fn started(body: &Value, index: usize) -> Value {
    let mut body = body.clone();
    if let Some(start) = body.pointer_mut("/context/start_time/value") {
        *start = Value::String(format!(
            "2026-03-01T{:02}:{:02}:00Z",
            index.div_euclid(60),
            index.rem_euclid(60)
        ));
    }
    body
}

/// The executions of a query before its buffers are counted: past the five
/// after which a prepared statement may run its generic plan, as a running
/// server's statements do (PostgreSQL 18, "PREPARE", `plan_cache_mode`).
const WARM: usize = 8;

/// The executions whose buffers are counted.
const RUNS: usize = 8;

/// The shared buffers one execution of `shape` over `ehr` reads in its AQL
/// statement, found or read in, executed through the service as a request
/// runs it, from `pg_stat_statements`: the median of [`RUNS`] executions, each
/// counted alone (#7579).
async fn buffers(svc: &FerroEhrService, pool: &PgPool, shape: &Shape, ehr: EhrId) -> u64 {
    let request = AqlQueryRequest {
        fetch: shape.fetch,
        parameters: [("ehr_uid".to_owned(), Value::String(ehr.0.to_string()))].into(),
        ..AqlQueryRequest::default()
    };
    let run = async || {
        svc.execute_aql(shape.aql, None, &request)
            .await
            .unwrap_or_else(|e| panic!("{}: {e:?}", shape.name));
    };
    for _ in 0..WARM {
        run().await;
    }
    let mut each = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        sqlx::query(
            "SELECT pg_stat_statements_reset(0, (SELECT oid FROM pg_database \
             WHERE datname = current_database()), 0)",
        )
        .execute(pool)
        .await
        .expect("the statement statistics reset");
        run().await;
        let (read, calls): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(sum(shared_blks_hit + shared_blks_read), 0)::bigint, \
                 COALESCE(sum(calls), 0)::bigint \
             FROM pg_stat_statements \
             WHERE toplevel AND (query LIKE 'WITH \"q\" AS MATERIALIZED%' OR query LIKE 'SELECT COUNT(%' \
               OR query LIKE 'WITH \"ehr_pin\"%') \
               AND dbid = (SELECT oid FROM pg_database WHERE datname = current_database())",
        )
        .fetch_one(pool)
        .await
        .expect("the statement statistics read");
        assert_eq!(calls, 1, "{}: one AQL statement an execution", shape.name);
        each.push(u64::try_from(read).unwrap_or_default());
    }
    each.sort_unstable();
    each.get(RUNS.div_euclid(2)).copied().unwrap_or_default()
}

/// Each single-EHR query of the benchmark's shape reads at most its ceiling.
#[tokio::test]
async fn a_single_ehr_query_of_the_benchmarks_shape_stays_within_its_buffers() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = Box::pin(seeded(&svc, &pool)).await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("the statement statistics are kept");
    let mut report = String::new();
    let mut over = false;
    for shape in &SHAPES {
        let read = buffers(&svc, &pool, shape, ehr).await;
        over |= read > shape.ceiling;
        writeln!(
            report,
            "{}: {read} buffers, ceiling {}",
            shape.name, shape.ceiling
        )
        .expect("a String takes the report");
    }
    eprintln!("{report}");
    assert!(
        !over,
        "a single-EHR query reads past its ceiling:\n{report}"
    );
}

/// A sorted page answers the first rows of the whole sorted statement, every
/// cell of its projection with them, whether its steps bind before the sort
/// or after the page: the same sort keys, and rows the whole sort answers.
#[tokio::test]
async fn a_sorted_page_answers_the_first_rows_of_the_whole_sort() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = Box::pin(seeded(&svc, &pool)).await;
    for (shape, key) in [(&SHAPES[0], 3), (&SHAPES[3], 2)] {
        let rows = async |fetch| {
            let request = AqlQueryRequest {
                fetch,
                parameters: [("ehr_uid".to_owned(), Value::String(ehr.0.to_string()))].into(),
                ..AqlQueryRequest::default()
            };
            svc.execute_aql(shape.aql, None, &request)
                .await
                .unwrap_or_else(|e| panic!("{}: {e:?}", shape.name))
                .result_set
                .to_value()
                .expect("the result set serializes")["rows"]
                .as_array()
                .cloned()
                .expect("a rows array")
        };
        let page = rows(shape.fetch).await;
        let whole = rows(None).await;
        let wanted = usize::try_from(shape.fetch.unwrap_or_default())
            .expect("a small fetch")
            .min(whole.len());
        let keys = |rows: &[Value]| rows.iter().map(|row| row[key].clone()).collect::<Vec<_>>();
        assert!(
            page.len() == wanted
                && keys(&page) == keys(whole.get(..wanted).unwrap_or_default())
                && page.iter().all(|row| whole.contains(row)),
            "{}: the page is the first rows of the whole sort\npage {page:#?}",
            shape.name
        );
    }
}

/// Whether the statement `sql` binds steps after its page.
fn binds_after_the_page(sql: &str) -> bool {
    crate::served_q::query_text(sql).contains(r#"AS "dq""#)
}

/// A step under a single-valued attribute that only the SELECT reads binds
/// after a sorted page; a sort key or a condition that reads it, or a
/// multi-valued step below it, keeps it in the page.
#[test]
fn only_a_step_the_select_alone_reads_binds_after_the_page() {
    let pinned = "FROM EHR e[ehr_id/value='0192e2a4-7c1d-7d8e-9f00-000000000001'] \
                  CONTAINS COMPOSITION c";
    let lowered = |aql: String| aql_sql_with(&aql, &Params::default(), Vec::new(), Some(20)).sql;
    let chart = lowered(format!(
        "SELECT c/uid/value, c/context/start_time/value {pinned} \
         ORDER BY c/context/start_time/value DESC"
    ));
    assert!(binds_after_the_page(&chart), "{chart}");
    for aql in [
        format!(
            "SELECT c/context/start_time/value {pinned} \
             ORDER BY c/context/setting/defining_code/code_string"
        ),
        format!(
            "SELECT c/context/start_time/value {pinned} \
             WHERE c/context/setting/defining_code/code_string = '238' \
             ORDER BY c/context/start_time/value DESC"
        ),
        format!(
            "SELECT c/context/start_time/value, \
             c/context/other_context[at0001]/items[at0002]/value/value {pinned} \
             ORDER BY c/context/start_time/value DESC"
        ),
        format!("SELECT c/context/start_time/value {pinned}"),
    ] {
        let sql = lowered(aql.clone());
        assert!(!binds_after_the_page(&sql), "{aql}\n{sql}");
    }
}

/// The `CTE Scan` nodes of `node` and its children that ran more than once
/// over more than `rows` rows, by CTE name.
fn rescanned(node: &Value, rows: f64, out: &mut Vec<String>) {
    let number = |key: &str| node.get(key).and_then(Value::as_f64).unwrap_or_default();
    if node.get("Node Type").and_then(Value::as_str) == Some("CTE Scan")
        && number("Actual Loops") > 1.0
        && number("Actual Rows") > rows
    {
        out.push(format!(
            "{} ({} rows, {} loops)",
            node.get("CTE Name")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            number("Actual Rows"),
            number("Actual Loops")
        ));
    }
    for child in node
        .get("Plans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        rescanned(child, rows, out);
    }
}

/// The chart query joins the pinned EHR's rows it reads once by hash: no CTE
/// of them is scanned again for each row of another, as a nested loop over
/// one estimated row does (#7607).
#[tokio::test]
async fn a_single_ehr_query_scans_each_of_its_ctes_once() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = Box::pin(seeded(&svc, &pool)).await;
    let Some(chart) = SHAPES.iter().find(|shape| shape.name == "chart") else {
        panic!("the chart shape is listed");
    };
    let aql = chart.aql.replace("$ehr_uid", &format!("'{}'", ehr.0));
    let mut tx = crate::storage_plans::explain_tx(&pool).await;
    sqlx::query("SET LOCAL plan_cache_mode = force_generic_plan")
        .execute(&mut *tx)
        .await
        .expect("generic plans");
    let prepared = aql_sql_with(&aql, &Params::default(), Vec::new(), chart.fetch);
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("{}{}", crate::storage_plans::EXPLAIN, prepared.sql)),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the chart statement");
    tx.rollback().await.expect("roll the explain back");
    let mut found = Vec::new();
    rescanned(&plan[0]["Plan"], 20.0, &mut found);
    assert!(
        found.is_empty(),
        "the chart statement rescans its CTEs: {found:?}"
    );
}
