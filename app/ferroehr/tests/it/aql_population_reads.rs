// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a population statement reads of the versions it serves (#7554).
//!
//! The four shapes are cdr-benchmark v0.24.0's population queries that read
//! more than EHRbase: the whole composition of a template and of an
//! archetype, the compositions holding one of two classes, and an ACTION with
//! its state. A statement over the population reads the served facts of its
//! versions off its own rows, a whole root object off its version, a template id off its version row, a root archetype through
//! `idx_node_hot_ehr_entry` alone, and an `OR` of classes no path reads as
//! one `EXISTS`. Each test holds that the statement answers what it answered:
//! a `LIMIT` larger than the answer streams the rows of the unlimited
//! statement (QUERY master03 §LIMIT), and the facts of the served versions are
//! those of each version read by key. No openEHR spec governs access paths
//! or the cost of a query: our own design.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde_json::Value;
use sqlx::{Connection as _, PgPool};

use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::db::acquire::acquire;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::kept_plan::{MODES, explain_prepared};
use crate::storage_plans::aql_sql_with;

/// One population query of the benchmark's shape: its name, its AQL, and the
/// most shared buffers it may read at a `fetch` of [`FETCH`].
struct Shape {
    name: &'static str,
    aql: &'static str,
    ceiling: u64,
}

/// The `fetch` the shapes run under, a fifth of the store's compositions.
const FETCH: i64 = 100;

// NOTE: our own design (#7554), each ceiling is the figure measured on this store plus 15%.
const SHAPES: [Shape; 4] = [
    Shape {
        name: "composition by template",
        aql: "SELECT c FROM EHR e CONTAINS COMPOSITION c \
              WHERE c/archetype_details/template_id/value = $template_id",
        ceiling: 388,
    },
    Shape {
        name: "composition by archetype",
        aql: "SELECT c FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]",
        ceiling: 653,
    },
    Shape {
        name: "observation or instruction",
        aql: "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
              CONTAINS (OBSERVATION o OR INSTRUCTION i)",
        ceiling: 1021,
    },
    Shape {
        name: "action state",
        aql: "SELECT c/uid/value, a/name/value, a/ism_transition/current_state/value \
              FROM EHR e CONTAINS COMPOSITION c CONTAINS ACTION a",
        ceiling: 4955,
    },
];

/// The template the store's encounter compositions carry.
async fn template_id(pool: &PgPool) -> String {
    sqlx::query_scalar(
        "SELECT template_id FROM clinical.vo_head \
         WHERE root_archetype = 'openEHR-EHR-COMPOSITION.encounter.v1' LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .expect("the store holds an encounter")
}

/// The request that runs a shape under `fetch` with the template bound.
fn request(fetch: Option<i64>, template: &str) -> AqlQueryRequest {
    AqlQueryRequest {
        fetch,
        parameters: [("template_id".to_owned(), Value::String(template.to_owned()))].into(),
        ..AqlQueryRequest::default()
    }
}

/// The SQL a shape lowers to over the population, under `limit`.
fn lowered(aql: &str, limit: Option<i64>) -> ferroehr::aql::sql::PreparedQuery {
    let params = Params::default().with("template_id", ParamValue::Str("vital_signs".to_owned()));
    aql_sql_with(aql, &params, Vec::new(), limit)
}

/// The executions of a query before its buffers are counted, past the five
/// after which a prepared statement may run its generic plan.
const WARM: usize = 8;

/// The executions whose buffers are counted.
const RUNS: usize = 8;

/// The shared buffers one execution of `shape` reads in its AQL statement.
async fn counted(
    svc: &FerroEhrService,
    pool: &PgPool,
    shape: &Shape,
    request: &AqlQueryRequest,
) -> u64 {
    sqlx::query(
        "SELECT pg_stat_statements_reset(0, (SELECT oid FROM pg_database \
         WHERE datname = current_database()), 0)",
    )
    .execute(pool)
    .await
    .expect("the statement statistics reset");
    svc.execute_aql(shape.aql, None, request)
        .await
        .unwrap_or_else(|e| panic!("{}: {e:?}", shape.name));
    let (read, calls): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(sum(shared_blks_hit + shared_blks_read), 0)::bigint, \
             COALESCE(sum(calls), 0)::bigint \
         FROM pg_stat_statements \
         WHERE toplevel AND query LIKE 'WITH \"q\" AS MATERIALIZED%' \
           AND dbid = (SELECT oid FROM pg_database WHERE datname = current_database())",
    )
    .fetch_one(pool)
    .await
    .expect("the statement statistics read");
    assert_eq!(calls, 1, "{}: one AQL statement an execution", shape.name);
    u64::try_from(read).unwrap_or_default()
}

/// The median of what [`RUNS`] executions of `shape` read, past [`WARM`] of them.
async fn buffers(svc: &FerroEhrService, pool: &PgPool, shape: &Shape, template: &str) -> u64 {
    let request = request(Some(FETCH), template);
    for _ in 0..WARM {
        svc.execute_aql(shape.aql, None, &request)
            .await
            .unwrap_or_else(|e| panic!("{}: {e:?}", shape.name));
    }
    let mut each = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        each.push(counted(svc, pool, shape, &request).await);
    }
    each.sort_unstable();
    each.get(RUNS.div_euclid(2)).copied().unwrap_or_default()
}

/// The store of `crate::aql_single_ehr_buffers`, with the statement
/// statistics kept.
async fn store() -> (testkit::TestDb, FerroEhrService, String) {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    Box::pin(crate::aql_single_ehr_buffers::seeded(&svc, &pool)).await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("the statement statistics are kept");
    let template = template_id(&pool).await;
    (db, svc, template)
}

/// The plans `shape` has over the store now, custom and generic, each with the buffers of
/// every node.
async fn plans(pool: &PgPool, shape: &Shape, template: &str) -> String {
    let params = Params::default().with("template_id", ParamValue::Str(template.to_owned()));
    let prepared = aql_sql_with(shape.aql, &params, Vec::new(), Some(FETCH));
    let mut told = String::new();
    for mode in MODES {
        let mut conn = acquire(pool).await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin the explain transaction");
        let plan = explain_prepared(&mut tx, &prepared, mode).await;
        tx.rollback().await.expect("roll the explain back");
        write!(told, "{}, {mode}:\n{plan:#}\n", shape.name).expect("a String takes the plan");
    }
    told
}

/// Each population query of the benchmark's shape reads at most its ceiling. One past it
/// prints its plans.
#[tokio::test]
async fn a_population_query_of_the_benchmarks_shape_stays_within_its_buffers() {
    let (db, svc, template) = store().await;
    let pool = db.pool();
    let mut report = String::new();
    let mut over = String::new();
    for shape in &SHAPES {
        let read = buffers(&svc, &pool, shape, &template).await;
        if read > shape.ceiling {
            over.push_str(&plans(&pool, shape, &template).await);
        }
        writeln!(
            report,
            "{}: {read} buffers, ceiling {}",
            shape.name, shape.ceiling
        )
        .expect("a String takes the report");
    }
    eprintln!("{report}");
    assert!(
        over.is_empty(),
        "a population query reads past its ceiling:\n{report}\n{over}"
    );
}

/// A service over pools of one connection each, and its clinical pool.
async fn one_connection(db: &testkit::TestDb) -> (FerroEhrService, PgPool) {
    let mut settings = ferroehr::db::DbConfig::new(db.url());
    settings.max_connections = Some(1);
    settings.min_connections = Some(0);
    let pools = ferroehr::db::connect_domains(&settings)
        .await
        .expect("the domain pools connect");
    let clinical = pools.get(ferroehr::db::domain::Domain::Clinical).clone();
    (FerroEhrService::new(&pools), clinical)
}

/// The runs of one search on one connection: past the two sightings that make
/// its text a shape and the five executions after which PostgreSQL may keep a
/// plan that knows no value.
const REPEATED: usize = 20;

/// A population query repeated on one connection reads in its last run what its
/// first may read, so the connection keeps no plan made without the values
/// (#8870).
#[tokio::test]
async fn a_population_query_repeated_on_one_connection_stays_within_its_buffers() {
    let (db, _, template) = store().await;
    let pool = db.pool();
    let request = request(Some(FETCH), &template);
    let mut report = String::new();
    let mut over = false;
    for shape in &SHAPES {
        let (svc, _) = one_connection(&db).await;
        let mut each = Vec::with_capacity(REPEATED);
        for _ in 0..REPEATED {
            each.push(counted(&svc, &pool, shape, &request).await);
        }
        over |= each.last().is_none_or(|last| *last > shape.ceiling);
        writeln!(
            report,
            "{}: {each:?} buffers, ceiling {}",
            shape.name, shape.ceiling
        )
        .expect("a String takes the report");
    }
    eprintln!("{report}");
    assert!(
        !over,
        "a repeated population query reads past its ceiling:\n{report}"
    );
}

/// Each shape streamed toward a LIMIT larger than its answer answers the rows
/// of the unlimited statement, and it answers some.
#[tokio::test]
async fn a_streamed_population_query_answers_what_the_flat_statement_answers() {
    let (_db, svc, template) = store().await;
    for shape in &SHAPES {
        let rows = async |fetch| -> BTreeSet<String> {
            svc.execute_aql(shape.aql, None, &request(fetch, &template))
                .await
                .unwrap_or_else(|e| panic!("{}: {e:?}", shape.name))
                .result_set
                .to_value()
                .expect("the result set serializes")["rows"]
                .as_array()
                .expect("a rows array")
                .iter()
                .map(Value::to_string)
                .collect()
        };
        let flat = rows(None).await;
        assert!(!flat.is_empty(), "{}: the store answers it", shape.name);
        assert_eq!(rows(Some(10_000)).await, flat, "{}", shape.name);
    }
}

/// The facts of the versions a population statement served, as its first row
/// selects them, are those of each version and its root node read by key.
#[tokio::test]
async fn the_served_facts_are_those_of_each_version_read_by_key() {
    let (db, _svc, template) = store().await;
    let pool = db.pool();
    for shape in &SHAPES {
        let params = Params::default().with("template_id", ParamValue::Str(template.clone()));
        let prepared = aql_sql_with(shape.aql, &params, Vec::new(), Some(FETCH));
        let whole = if prepared.sql.contains(r#""col0_vo""#) {
            r#" UNION SELECT r."col0_vo", r."col0_sv" FROM r"#
        } else {
            ""
        };
        let sql = format!(
            "WITH r AS MATERIALIZED ({}), \
             s AS (SELECT v.ehr_id, v.kind, v.template_id, v.origins, v.creating_system_id, \
               (SELECT COALESCE(n.data->>'archetype_node_id', \
                 ext.node_archetype_node_id(n.archetype, n.rm_version)) FROM clinical.node n \
                WHERE n.tier = 'hot' AND n.vo_id = v.vo_id AND n.sys_version = v.content_key \
                AND n.num = 0) AS archetype \
               FROM (SELECT r.\"access_vo_0\", r.\"access_sv_0\" FROM r{whole}) a(vo_id, sys_version) \
               JOIN clinical.version v ON v.tier = 'hot' AND v.vo_id = a.vo_id \
               AND v.sys_version = a.sys_version) \
             SELECT (SELECT max(served_total) FROM r), \
               (SELECT count(DISTINCT o.origin) FROM s, \
                 jsonb_array_elements_text(coalesce(s.origins, jsonb_build_array(s.creating_system_id))) o(origin)), \
               (SELECT max(served_content::text) FROM r), \
               (SELECT coalesce(jsonb_agg(jsonb_build_array(d.ehr_id, d.kind, d.template_id, \
                 d.archetype) ORDER BY d.ehr_id, d.kind, d.template_id, d.archetype), '[]'::jsonb)::text \
                FROM (SELECT DISTINCT s.ehr_id, s.kind, s.template_id, s.archetype FROM s) d)",
            prepared.sql
        );
        let (total, expected_total, content, expected_content): (i64, i64, String, String) =
            sqlx::query_as_with(sqlx::AssertSqlSafe(sql), prepared.values)
                .fetch_one(&pool)
                .await
                .unwrap_or_else(|e| panic!("{}: {e:?}", shape.name));
        assert_eq!(total, expected_total, "{}: the served origins", shape.name);
        assert_eq!(
            content, expected_content,
            "{}: the served content",
            shape.name
        );
    }
}

/// A population statement carries the served facts of its versions on its
/// own rows and returns only its own columns, reads no root node row for a
/// whole root object or a template id, enters through the root's archetype,
/// and tests an `OR` of classes no path reads in one `EXISTS`; a statement
/// over named EHRs keeps its reads.
#[test]
fn a_population_statement_reads_each_version_once() {
    let root_row = r#"(SELECT * FROM "node" WHERE"#;
    let held = r#"AS "served_vo""#;
    for shape in &SHAPES {
        let sql = lowered(shape.aql, Some(FETCH)).sql.to_string();
        let q = crate::served_q::query_text(&sql);
        assert!(
            q.contains(held) && sql.contains("FROM q) c") && !sql.contains(r#"SELECT "q".*"#),
            "{}: the facts stay in q: {sql}",
            shape.name
        );
        match shape.name {
            "composition by template" => {
                assert!(!q.contains(root_row), "no root row: {q}");
            }
            "composition by archetype" => {
                assert!(
                    q.contains(r#"FROM (SELECT "ea"#) && !q.contains(root_row),
                    "the archetype is the entry and no root row is read: {q}"
                );
            }
            "observation or instruction" => {
                assert_eq!(q.matches("EXISTS(").count(), 1, "one EXISTS: {q}");
            }
            _ => {}
        }
    }
    let named = aql_sql_with(
        SHAPES[0].aql,
        &Params::default().with("template_id", ParamValue::Str("t".to_owned())),
        vec![crate::fixtures::ehr("0190d5a8-2f4e-7c52-9a1e-4f6b2c3d4e5f")],
        Some(FETCH),
    )
    .sql
    .to_string();
    assert!(
        !named.contains(held),
        "named EHRs keep their reads: {named}"
    );
}

/// The templates a store of many holds, each searched by a request of its own.
const TEMPLATES: usize = 400;

/// Searches by 400 templates on one connection leave the statement of one patient
/// prepared, and at most the bounded number of their texts run by name (#8870).
#[tokio::test]
async fn searches_by_many_templates_close_no_statement_of_a_patient() {
    let (db, _, _) = store().await;
    let pool = db.pool();
    sqlx::query(
        "INSERT INTO clinical.template_ref (template_id, provisioned) \
         SELECT 'Searched ' || n, true FROM generate_series(1, $1) AS n",
    )
    .bind(i32::try_from(TEMPLATES).expect("a small number"))
    .execute(&pool)
    .await
    .expect("the template ids");
    let ehr: uuid::Uuid = sqlx::query_scalar(
        "SELECT ehr_id FROM clinical.vo_head WHERE kind = 'COMPOSITION' LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .expect("an EHR with a composition");
    let (svc, one) = one_connection(&db).await;
    let patient = async || {
        let request = AqlQueryRequest {
            parameters: [("ehr".to_owned(), Value::String(ehr.to_string()))].into(),
            ..AqlQueryRequest::default()
        };
        svc.execute_aql(
            "SELECT c/uid/value FROM EHR e[ehr_id/value=$ehr] CONTAINS COMPOSITION c",
            None,
            &request,
        )
        .await
        .expect("the patient's query");
    };
    let prepared = async |like: &str| -> Vec<String> {
        sqlx::query_scalar(
            "SELECT name || ' ' || prepare_time FROM pg_prepared_statements \
             WHERE statement LIKE $1 AND statement NOT LIKE '%pg_prepared_statements%' ORDER BY 1",
        )
        .bind(like)
        .fetch_all(&one)
        .await
        .expect("the connection's statements")
    };
    for _ in 0..3 {
        patient().await;
    }
    let before = prepared("%vo_head%").await;
    assert!(!before.is_empty(), "the patient's statement runs by name");
    let template = SHAPES.first().expect("the shape by template");
    for n in 1..=TEMPLATES {
        for _ in 0..3 {
            svc.execute_aql(
                template.aql,
                None,
                &request(Some(FETCH), &format!("Searched {n}")),
            )
            .await
            .expect("the search by template");
        }
    }
    let named = prepared("%'Searched %").await.len();
    let after = prepared("%vo_head%").await;
    eprintln!(
        "{TEMPLATES} templates: {named} texts run by name, {} held",
        after.len()
    );
    assert!(
        named > 0 && named <= ferroehr::aql::lineage::stated::MOST,
        "{named} texts run by name"
    );
    assert!(
        before.iter().all(|statement| after.contains(statement)),
        "a statement of the patient was closed: {before:?} of {after:?}"
    );
}

/// A template id is stated as a constant PostgreSQL reads back
/// as the id, whatever it holds (#8870).
#[tokio::test]
async fn a_stated_template_id_reads_back_as_itself() {
    use sea_query::QueryBuilder as _;

    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let long = "x".repeat(20_000);
    let held = [
        "Vital signs",
        "it's",
        r"\'; DROP TABLE ehr; --",
        "a\tb\nc",
        "血圧 ☃ $1 ? %",
        long.as_str(),
    ];
    let template = SHAPES.first().expect("the shape by template").aql;
    for id in held {
        let params = Params::default().with("template_id", ParamValue::Str(id.to_owned()));
        let text = |held: bool| {
            let (ir, mut ctx) =
                crate::storage_plans::planned(template, &params, Vec::new(), Some(FETCH));
            if held {
                ctx.archetype_lineage = std::sync::Arc::new(
                    ferroehr::aql::lineage::ArchetypeLineage::default()
                        .with_templates([id.to_owned()].into()),
                );
            }
            ferroehr::aql::sql::build(&ir, &params, &ctx)
                .expect("the AQL lowers to SQL")
                .sql
        };
        let constant = sea_query::PostgresQueryBuilder.value_to_string(&id.into());
        assert!(text(true).contains(&constant), "{id:?} is stated");
        assert!(
            !text(false).contains(&constant),
            "an unknown id stays bound"
        );
        let read: String = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {constant}")))
            .fetch_one(&pool)
            .await
            .expect("the constant reads");
        assert_eq!(read, id);
    }
}
