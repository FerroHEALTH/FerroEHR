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
//! content. Each query is explained twice and the second count is held to its
//! ceiling; the store's page layout moves a count by up to a tenth from one
//! seed to the next. No openEHR spec governs
//! the cost of a query: our own design.

use std::fmt::Write as _;

use serde_json::Value;
use sqlx::PgPool;

use ferroehr::aql::ir::{ParamValue, Params};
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

// NOTE: our own design (#7543), each ceiling is the highest of four runs on this store plus 15%.
const SHAPES: [Shape; 6] = [
    Shape {
        name: "chart",
        aql: "SELECT c/uid/value, c/name/value, c/archetype_details/template_id/value, \
              c/context/start_time/value \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              ORDER BY c/context/start_time/value DESC",
        fetch: Some(20),
        ceiling: 810,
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
        ceiling: 850,
    },
    Shape {
        name: "temperature trend",
        aql: "SELECT o/data[at0002]/events[at0003]/time/value, \
              o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.body_temperature.v2] \
              ORDER BY o/data[at0002]/events[at0003]/time/value DESC",
        fetch: Some(50),
        ceiling: 855,
    },
    Shape {
        name: "problem list",
        aql: "SELECT c/uid/value, ev/data[at0001]/items[at0002]/value/value, \
              c/context/start_time/value \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS EVALUATION ev[openEHR-EHR-EVALUATION.problem_diagnosis.v1] \
              ORDER BY c/context/start_time/value DESC",
        fetch: Some(50),
        ceiling: 960,
    },
    Shape {
        name: "latest pulse",
        aql: "SELECT o/data[at0002]/events[at0003]/time/value, \
              o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude \
              FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c \
              CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.pulse.v2] \
              ORDER BY o/data[at0002]/events[at0003]/time/value DESC",
        fetch: Some(1),
        ceiling: 755,
    },
    Shape {
        name: "count",
        aql: "SELECT count(c) FROM EHR e[ehr_id/value=$ehr_uid] CONTAINS COMPOSITION c",
        fetch: None,
        ceiling: 167,
    },
];

/// The store: [`EHRS`] EHRs of [`COMPOSITIONS`] compositions each, every
/// third updated, analyzed; returns the first EHR.
async fn seeded(svc: &FerroEhrService, pool: &PgPool) -> EhrId {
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
    crate::storage_plans::analyze_as_autovacuum(pool).await;
    ehrs.first().copied().expect("a seeded EHR")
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

/// The shared buffers the statement `aql` reads over `ehr`, found or read in,
/// as `EXPLAIN (ANALYZE, BUFFERS)` counts them under the planner's own choices.
async fn buffers(pool: &PgPool, shape: &Shape, ehr: EhrId) -> u64 {
    let params = Params::default().with("ehr_uid", ParamValue::Str(ehr.0.to_string()));
    let prepared = aql_sql_with(shape.aql, &params, Vec::new(), shape.fetch);
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!(
            "EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {}",
            prepared.sql
        )),
        prepared.values,
    )
    .fetch_one(pool)
    .await
    .expect("explain the statement");
    let root = &plan[0]["Plan"];
    ["Shared Hit Blocks", "Shared Read Blocks"]
        .iter()
        .filter_map(|key| root.get(*key).and_then(Value::as_u64))
        .sum()
}

/// Each single-EHR query of the benchmark's shape reads at most its ceiling.
#[tokio::test]
async fn a_single_ehr_query_of_the_benchmarks_shape_stays_within_its_buffers() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = Box::pin(seeded(&svc, &pool)).await;
    let mut report = String::new();
    let mut over = false;
    for shape in &SHAPES {
        let mut read = 0;
        for _ in 0..2 {
            read = buffers(&pool, shape, ehr).await;
        }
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
    crate::served_q::query_text(sql).starts_with(r#"SELECT "dq".*"#)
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
