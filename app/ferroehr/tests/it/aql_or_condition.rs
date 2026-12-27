// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a condition on a value costs over a whole CDR: the `OR` of the
//! viewer's query builder (#8300), and a comparison beside an archetype (#8473).
//!
//! "At least 350" also has to find a value stored as "> 300", so the builder
//! compares the magnitude or reads its `magnitude_status` (RM `data_types`,
//! `DV_QUANTIFIED.magnitude_status`). A range has an index anchor only as a
//! conjunct of its own. Beside an archetype over an at-code node, which is what
//! the builder writes, a statement that reads every match enters by the archetype
//! and the range together (`ferroehr::aql::sql`, #8473). The case prints the
//! time, the buffers and the estimated cost of each form. It bounds only the
//! buffers of the count beside an archetype, against the same count entered by
//! the archetype alone. No openEHR spec governs access paths: our own design.

use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::{Value, json};
use sqlx::{Executor as _, PgPool};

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

/// Prints what `aql` costs with the store in memory, as `what`, and returns
/// the buffers it read.
async fn measured(pool: &PgPool, what: &str, aql: &str) -> f64 {
    // The second run, with the store in memory.
    explain(pool, aql, true).await;
    let plan = explain(pool, aql, true).await;
    println!(
        "{what}: {} ms, {} buffers, estimated cost {}",
        plan[0]["Execution Time"],
        plan[0]["Plan"]["Shared Hit Blocks"],
        plan[0]["Plan"]["Total Cost"]
    );
    plan[0]["Plan"]["Shared Hit Blocks"]
        .as_f64()
        .expect("the root plan node reports its buffers")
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
                measured(&pool, &format!("{what}, {form}, {shape}"), &aql).await;
            }
        }
    }

    // A condition said twice under an `OR` answers the same and has no entry of
    // its own, so the statement enters by the archetype alone (#8473).
    let magnitude = format!("{VALUE}/magnitude");
    for (what, condition, most) in [
        ("one value in thirty", format!("{magnitude} >= 350"), 0.2),
        ("one value", format!("{magnitude} = 350"), 0.2),
        (
            "two values",
            format!("{magnitude} matches {{350, 351}}"),
            0.2,
        ),
        (
            "a window",
            format!("{magnitude} >= 350 AND {magnitude} < 353"),
            0.2,
        ),
        ("every value", format!("{magnitude} >= 0"), 1.5),
    ] {
        let twice = format!("({condition}) OR ({condition})");
        let (entered, plain) = (count(named, &condition), count(named, &twice));
        assert_eq!(
            counted(&svc, &entered).await,
            counted(&svc, &plain).await,
            "{what}: the entry changes no count"
        );
        let entry = measured(&pool, &format!("{what}, by the value, count"), &entered).await;
        let archetype = measured(&pool, &format!("{what}, by the archetype, count"), &plain).await;
        let page = |filter: &str| {
            format!(
                "SELECT c/uid/value AS uid, {magnitude} AS m FROM EHR e CONTAINS COMPOSITION c \
                 CONTAINS OBSERVATION {named} WHERE {filter} ORDER BY {magnitude} DESC LIMIT 50"
            )
        };
        for (entry, filter) in [("value", &condition), ("archetype", &twice)] {
            let what = format!("{what}, by the {entry}, ordered list");
            measured(&pool, &what, &page(filter)).await;
        }
        assert!(
            entry <= archetype * most,
            "{what}: the count reads at most {most} of the {archetype} buffers it reads by the \
             archetype alone: {entry}"
        );
    }
}
