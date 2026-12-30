// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a condition on a value costs over a whole CDR: the `OR` of the viewer's
//! query builder (#8300), and a comparison beside an archetype (#8473).
//!
//! "At least 350" also has to find a value stored as "> 300", so the builder
//! compares the magnitude or reads its `magnitude_status` (RM `data_types`,
//! `DV_QUANTIFIED.magnitude_status`). A range has an index anchor only as a
//! conjunct of its own, and under an archetype source over an at-code node, which
//! is what the builder writes, only where a look finds that it keeps few rows
//! (`ferroehr::aql::sql::range`, #8473). The first case prints the time, the
//! buffers and the estimated cost of the forms of the `OR`, and bounds none. The
//! others hold a statement and its look to the buffers of the same statement
//! entered by the archetype. No openEHR spec governs access paths: our own design.

use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use sea_query_sqlx::SqlxValues;
use serde_json::{Value, json};
use sqlx::{Executor as _, PgPool};

use crate::aql_range_beside_archetype::{Statements, assert_memory_bounded, explained};
use crate::fixtures::{create_ehr, observation_composition, uv};
use crate::latest_head_fan_out::{explain, grow};

/// Compositions with a plain magnitude, from 60 to 359.
const PLAIN: u32 = 60_000;
/// Compositions with the magnitude 300 and the status `>`.
const BOUNDED: u32 = 600;
/// The value every composition holds.
const VALUE: &str = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value";

/// Copies the composition `vo` `copies` times under ids that carry `mark`, its
/// value's number `number`.
async fn copied(pool: &PgPool, vo: &str, copies: u32, mark: &str, number: &str) {
    let id = format!("('00000000-0000-4000-{mark}-' || lpad(to_hex(i), 12, '0'))::uuid");
    let of = format!("b.vo_id = '{vo}'");
    for table in ["version", "vo_head"] {
        grow(pool, (table, copies), &of, &[("vo_id", &id)]).await;
    }
    let number = format!("CASE WHEN b.rm_type = 'ELEMENT' THEN {number} ELSE b.value_num END");
    grow(
        pool,
        ("node", copies),
        &of,
        &[("vo_id", &id), ("value_num", &number)],
    )
    .await;
}

/// The store of [`PLAIN`] and [`BOUNDED`] copies, with its statistics.
async fn store(svc: &FerroEhrService, pool: &PgPool) {
    let ehr = create_ehr(svc).await;
    let plain = observation_composition("plain", 40.0);
    let mut bounded = observation_composition("bounded", 300.0);
    *bounded
        .pointer_mut("/content/0/data/events/0/data/items/0/value")
        .expect("the value of the observation") = json!({
        "_type": "DV_QUANTITY", "magnitude": 300.0, "magnitude_status": ">", "units": "mm[Hg]"
    });
    for (body, copies, mark, number) in [
        (&plain, PLAIN, "a000", "60 + i % 300"),
        (&bounded, BOUNDED, "b000", "b.value_num"),
    ] {
        let first = svc
            .create_composition(ehr, uv(body, "249", None))
            .await
            .expect("commit the copied composition");
        copied(pool, &first.vo_id.to_string(), copies, mark, number).await;
    }
    for table in ["version", "vo_head", "node"] {
        pool.execute(sqlx::AssertSqlSafe(format!("VACUUM (ANALYZE) {table}")))
            .await
            .expect("take the statistics of the store");
    }
}

/// The one number `aql` counts.
async fn counted(svc: &FerroEhrService, aql: &str) -> Value {
    svc.execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .expect("the count runs")
        .result_set
        .to_value()
        .expect("a result set")
        .pointer("/rows/0/0")
        .cloned()
        .expect("one count")
}

#[tokio::test]
async fn the_or_of_the_query_builder_is_measured_against_the_comparison_alone() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    store(&svc, &pool).await;

    let alone = format!("{VALUE}/magnitude >= 350");
    let either = format!("({alone} OR {VALUE}/magnitude_status matches {{'>', '>='}})");
    let count = |source: &str, filter: &str| {
        format!(
            "SELECT COUNT(DISTINCT c/uid/value) AS n FROM EHR e CONTAINS COMPOSITION c \
             CONTAINS OBSERVATION {source} WHERE {filter}"
        )
    };
    let named = "o[openEHR-EHR-OBSERVATION.minimal.v1]";
    for source in [named, "o"] {
        assert_eq!(
            counted(&svc, &count(source, &alone)).await,
            json!(PLAIN.div_euclid(30)),
            "{source}: the values from 350 on"
        );
        assert_eq!(
            counted(&svc, &count(source, &either)).await,
            json!(PLAIN.div_euclid(30) + BOUNDED + 1),
            "{source}: and those known only to lie above 300"
        );
    }

    for (what, source) in [("the builder's source", named), ("no archetype", "o")] {
        for (form, filter) in [("alone", &alone), ("with OR", &either)] {
            let list = format!(
                "SELECT c/context/start_time/value AS t, c/uid/value AS uid \
                 FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION {source} \
                 WHERE {filter} ORDER BY c/context/start_time/value DESC LIMIT 50"
            );
            for (shape, aql) in [("count", count(source, filter)), ("list", list)] {
                // The second run, with the store in memory.
                explain(&pool, &aql, true).await;
                let plan = explain(&pool, &aql, true).await;
                println!(
                    "{what}, {form}, {shape}: {} ms, {} buffers, estimated cost {}",
                    plan[0]["Execution Time"],
                    plan[0]["Plan"]["Shared Hit Blocks"],
                    plan[0]["Plan"]["Total Cost"]
                );
            }
        }
    }
}

/// Compositions of [`SCARCE_ARCHETYPE`] for every hundred plain ones.
const SCARCE_PERCENT: u32 = 5;
/// An archetype that shares the at-codes of the plain compositions.
const SCARCE_ARCHETYPE: &str = "openEHR-EHR-OBSERVATION.scarce.v1";

/// A store of `plain` compositions with magnitudes from 60 to 359 and
/// [`SCARCE_PERCENT`] of them more under [`SCARCE_ARCHETYPE`], from 200 to 299.
async fn shared_code_store(svc: &FerroEhrService, pool: &PgPool, plain: u32) {
    let ehr = create_ehr(svc).await;
    let body = observation_composition("plain", 60.0);
    let mut scarce = observation_composition("scarce", 200.0);
    let entry = &mut scarce["content"][0];
    entry["archetype_node_id"] = json!(SCARCE_ARCHETYPE);
    entry["archetype_details"]["archetype_id"]["value"] = json!(SCARCE_ARCHETYPE);
    let few = (plain * SCARCE_PERCENT).div_euclid(100);
    for (body, copies, mark, number) in [
        (&body, plain, "a000", "60 + i % 300"),
        (&scarce, few, "c000", "200 + i % 100"),
    ] {
        let first = svc
            .create_composition(ehr, uv(body, "249", None))
            .await
            .expect("commit the copied composition");
        copied(pool, &first.vo_id.to_string(), copies, mark, number).await;
    }
    for table in ["version", "vo_head", "node"] {
        pool.execute(sqlx::AssertSqlSafe(format!("VACUUM (ANALYZE) {table}")))
            .await
            .expect("take the statistics of the store");
    }
}

/// The time in milliseconds and the buffers of a statement, its second run.
async fn cost(pool: &PgPool, what: &str, sql: &str, values: SqlxValues) -> (f64, f64) {
    explained(pool, sql, values.clone()).await;
    let plan = explained(pool, sql, values).await;
    assert_memory_bounded(what, &plan);
    let number = |member: &str| {
        plan.pointer(member)
            .and_then(Value::as_f64)
            .expect("the plan reports its time and its buffers")
    };
    (
        number("/0/Execution Time"),
        number("/0/Plan/Shared Hit Blocks") + number("/0/Plan/Shared Read Blocks"),
    )
}

/// Holds each count and ordered page over a store of `plain` compositions to a
/// share of the buffers it reads entered by the archetype, its looks included:
/// a fifth where the range keeps few rows, and one in twenty more than all of
/// them where it keeps many and the statement is the same.
async fn hold_beside_the_archetype(plain: u32) {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    shared_code_store(&svc, &pool, plain).await;
    let common = "openEHR-EHR-OBSERVATION.minimal.v1";
    let magnitude = format!("{VALUE}/magnitude");
    for (what, archetype, filter, entered) in [
        (
            "one value in thirty",
            common,
            format!("{magnitude} >= 350"),
            true,
        ),
        ("one value", common, format!("{magnitude} = 350"), true),
        (
            "two values",
            common,
            format!("{magnitude} matches {{350, 351}}"),
            true,
        ),
        ("half", common, format!("{magnitude} >= 210"), false),
        ("every value", common, format!("{magnitude} >= 0"), false),
        // The shape of cdr-benchmark's `bp_cohort_count` (#7554): the range keeps
        // many times the rows the archetype has.
        (
            "a shared at-code",
            SCARCE_ARCHETYPE,
            format!("{magnitude} >= 140"),
            false,
        ),
        (
            "no value",
            SCARCE_ARCHETYPE,
            format!("{magnitude} >= 1000"),
            true,
        ),
    ] {
        let from = format!(
            "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{archetype}] WHERE {filter}"
        );
        for (shape, aql) in [
            (
                "count",
                format!("SELECT COUNT(DISTINCT c/uid/value) AS n {from}"),
            ),
            (
                "ordered page",
                format!("SELECT c/uid/value AS uid {from} ORDER BY {magnitude} DESC LIMIT 50"),
            ),
        ] {
            let what = format!("{plain} compositions, {what}, {shape}");
            let statements = Statements::of(&aql);
            assert_eq!(statements.entered(&pool).await, entered, "{what}");
            let asked = std::time::Instant::now();
            statements.entered(&pool).await;
            let asked = asked.elapsed().as_secs_f64() * 1000.0;
            let (mut look_ms, mut look_buffers) = (0.0, 0.0);
            for (sql, values) in statements.looked(&pool).await {
                let (ms, buffers) = cost(&pool, &what, &sql, values).await;
                look_ms += ms;
                look_buffers += buffers;
            }
            let run = statements.by_archetype();
            let (archetype_ms, archetype_buffers) = cost(&pool, &what, &run.sql, run.values).await;
            let (run_ms, run_buffers) = if entered {
                let run = statements.by_value();
                cost(&pool, &what, &run.sql, run.values).await
            } else {
                (archetype_ms, archetype_buffers)
            };
            println!(
                "{what}: look {look_ms} ms, {look_buffers} buffers, {asked:.1} ms with its \
                 estimate and both round trips; statement {run_ms} ms, \
                 {run_buffers} buffers; by the archetype {archetype_ms} ms, \
                 {archetype_buffers} buffers"
            );
            let most = if entered { 0.2 } else { 1.05 };
            assert!(
                look_buffers + run_buffers <= archetype_buffers * most,
                "{what}: at most {most} of the {archetype_buffers} buffers read by the \
                 archetype: a look of {look_buffers} and a statement of {run_buffers}"
            );
        }
    }
}

#[tokio::test]
async fn a_range_beside_an_archetype_never_reads_more_than_the_archetype_alone() {
    hold_beside_the_archetype(PLAIN).await;
}

/// The same at ten times the store, for the stress lane
/// (`.github/workflows/test-stress.yml`, `ignored`).
#[tokio::test]
#[ignore = "a store of 630 000 compositions, for a dispatched run"]
async fn a_range_beside_an_archetype_holds_at_ten_times_the_store() {
    hold_beside_the_archetype(PLAIN * 10).await;
}
