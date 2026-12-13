// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A population statement enters through the content it asks for, and the
//! aggregates of one path share its walk (#7554).
//!
//! A statement over the population that streams toward its LIMIT reads its
//! versions from the node rows its WHERE `EXISTS` or its contained source
//! names, and the aggregates of a path read its items once per row. Each
//! test holds that the statement answers what the plain shape answers: a
//! `LIMIT` larger than the answer streams the same rows as the unlimited
//! statement (QUERY master03 §LIMIT), a version superseded by one that drops
//! or gains the content answers as its trunk head does, and the shared walk
//! answers what each aggregate answers alone (QUERY master03 §Aggregate
//! functions). No openEHR spec governs access paths: our own design.

use std::collections::BTreeSet;

use ferroehr::aql::ir::Params;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::{Value, json};

use crate::fixtures::{base_composition, create_ehr, uv};
use crate::storage_plans::aql_sql_with;

/// The archetype of the OBSERVATION every composition here carries.
const OBS_ARCHETYPE: &str = "openEHR-EHR-OBSERVATION.minimal.v1";

/// The magnitude of the one ELEMENT of the OBSERVATION `o`.
const MAGNITUDE: &str = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude";

/// A composition named `name` whose OBSERVATION holds `magnitude`, carrying
/// a `feeder_audit` when `fed` (RM Common IM `FEEDER_AUDIT`).
fn composition(name: &str, magnitude: f64, fed: bool) -> Value {
    let mut c = base_composition();
    if let Some(details) = c
        .get_mut("archetype_details")
        .and_then(Value::as_object_mut)
    {
        details.remove("template_id");
    }
    if let Some(obj) = c.as_object_mut() {
        obj.remove("uid");
    }
    c["name"] = json!({ "_type": "DV_TEXT", "value": name });
    c["content"][0]["archetype_details"] = json!({
        "_type": "ARCHETYPED",
        "archetype_id": { "_type": "ARCHETYPE_ID", "value": OBS_ARCHETYPE },
        "rm_version": "1.1.0",
    });
    c["content"][0]["data"]["events"][0]["data"]["items"][0]["value"] =
        json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "mm[Hg]" });
    if fed {
        c["feeder_audit"] = json!({
            "_type": "FEEDER_AUDIT",
            "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "lab" }
        });
    }
    c
}

/// Commits `body` as a new composition of `ehr`, returning its version uid.
async fn create(svc: &FerroEhrService, ehr: &str, body: &Value) -> String {
    svc.create_composition(ehr.parse().expect("ehr uuid"), uv(body, "249", None))
        .await
        .unwrap_or_else(|e| panic!("create_composition: {e:?}"))
        .version_uid()
}

/// Commits `body` as the next version of `preceding` in `ehr`, returning its
/// version uid.
async fn update(svc: &FerroEhrService, ehr: &str, preceding: &str, body: &Value) -> String {
    let vo = preceding
        .split("::")
        .next()
        .expect("a version uid names its object");
    svc.update_composition(
        ehr.parse().expect("ehr uuid"),
        crate::fixtures::object(vo),
        uv(body, "251", Some(preceding)),
    )
    .await
    .unwrap_or_else(|e| panic!("update_composition: {e:?}"))
    .version_uid()
}

/// The rows `aql` answers over the population, with `fetch` as REST sets it.
async fn rows(svc: &FerroEhrService, aql: &str, fetch: Option<i64>) -> Vec<Value> {
    let request = AqlQueryRequest {
        fetch,
        ..AqlQueryRequest::default()
    };
    let result = svc
        .execute_aql(aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("query {aql:?}: {e:?}"))
        .result_set
        .to_value()
        .expect("the result set renders");
    result["rows"].as_array().expect("rows array").clone()
}

/// The rows of `aql` as a set of their JSON text.
async fn row_set(svc: &FerroEhrService, aql: &str, fetch: Option<i64>) -> BTreeSet<String> {
    rows(svc, aql, fetch)
        .await
        .iter()
        .map(Value::to_string)
        .collect()
}

/// The SQL `aql` lowers to over the population, under `limit`.
fn lowered(aql: &str, limit: Option<i64>) -> String {
    aql_sql_with(aql, &Params::default(), Vec::new(), limit)
        .sql
        .to_string()
}

/// A population statement that streams toward its LIMIT enters a top-level
/// `EXISTS` through the rows of the path's type; a statement over named EHRs
/// and a statement without a LIMIT keep their own entry.
#[test]
fn an_exists_over_the_population_enters_through_its_type() {
    let aql = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE EXISTS c/feeder_audit";
    let streamed = lowered(aql, Some(500));
    let entry = r#"FROM (SELECT "va"#;
    assert!(
        streamed.contains(entry) && streamed.contains("IN ('FEEDER_AUDIT')"),
        "the statement enters through the FEEDER_AUDIT rows: {streamed}"
    );
    let named = aql_sql_with(
        aql,
        &Params::default(),
        vec![crate::fixtures::ehr("0190d5a8-2f4e-7c52-9a1e-4f6b2c3d4e5f")],
        Some(500),
    )
    .sql
    .to_string();
    assert!(!named.contains(entry), "named EHRs are the entry: {named}");
    let flat = lowered(aql, None);
    assert!(
        !flat.contains(entry),
        "an unlimited statement is flat: {flat}"
    );
    let negated = lowered(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE NOT EXISTS c/feeder_audit",
        Some(500),
    );
    assert!(
        !negated.contains(entry),
        "a negation implies no row: {negated}"
    );
}

/// A population statement that streams toward its LIMIT binds the contained
/// source to the rows its entry reads, with no `LATERAL` of its own.
#[test]
fn a_population_entry_is_the_source_itself() {
    let aql = format!(
        "SELECT c/uid/value, o/name/value FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[{OBS_ARCHETYPE}]"
    );
    let streamed = lowered(&aql, Some(500));
    assert!(
        streamed.contains(r#"FROM (SELECT "ea"#) && !streamed.contains(r#"SELECT "n2_s".*"#),
        "the source binds the entry's rows: {streamed}"
    );
}

/// The `EXISTS` entry answers every composition whose trunk head holds the
/// path and no other: one superseded by a version without a `feeder_audit`
/// is not answered, one superseded by a version with one is.
#[tokio::test]
async fn an_exists_answers_every_trunk_head_that_holds_the_path() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await.to_string();
    let other = create_ehr(&svc).await.to_string();
    let mut expected = BTreeSet::new();
    for (i, fed) in [true, false, true, false].into_iter().enumerate() {
        let name = format!("plain {i}");
        let uid = create(
            &svc,
            if i % 2 == 0 { &ehr } else { &other },
            &composition(&name, 100.0, fed),
        )
        .await;
        if fed {
            expected.insert(json!([uid]).to_string());
        }
    }
    let dropped = create(&svc, &ehr, &composition("dropped", 100.0, true)).await;
    update(&svc, &ehr, &dropped, &composition("dropped", 100.0, false)).await;
    let gained = create(&svc, &other, &composition("gained", 100.0, false)).await;
    let gained = update(&svc, &other, &gained, &composition("gained", 100.0, true)).await;
    expected.insert(json!([gained]).to_string());

    let aql = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE EXISTS c/feeder_audit";
    assert_eq!(row_set(&svc, aql, Some(500)).await, expected, "streamed");
    assert_eq!(row_set(&svc, aql, None).await, expected, "flat");
}

/// The population entry answers what the flat statement answers, through an
/// archetype and through a type alone, over versions superseded by ones that
/// keep the content and that move it to another archetype.
#[tokio::test]
async fn a_population_entry_answers_what_the_flat_statement_answers() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await.to_string();
    let other = create_ehr(&svc).await.to_string();
    for (i, magnitude) in [120.0, 150.0, 90.0].into_iter().enumerate() {
        create(
            &svc,
            &ehr,
            &composition(&format!("a {i}"), magnitude, false),
        )
        .await;
        create(
            &svc,
            &other,
            &composition(&format!("b {i}"), magnitude, i == 1),
        )
        .await;
    }
    let kept = create(&svc, &ehr, &composition("kept", 130.0, false)).await;
    update(&svc, &ehr, &kept, &composition("kept", 131.0, false)).await;
    let mut moved = composition("moved", 140.0, false);
    let first = create(&svc, &other, &moved).await;
    let elsewhere = "openEHR-EHR-OBSERVATION.elsewhere.v1";
    moved["content"][0]["archetype_node_id"] = json!(elsewhere);
    moved["content"][0]["archetype_details"]["archetype_id"]["value"] = json!(elsewhere);
    update(&svc, &other, &first, &moved).await;

    for (aql, answered) in [
        (
            format!(
                "SELECT c/uid/value, {MAGNITUDE} FROM EHR e CONTAINS COMPOSITION c \
                 CONTAINS OBSERVATION o[{OBS_ARCHETYPE}]"
            ),
            7,
        ),
        (
            format!(
                "SELECT c/uid/value, {MAGNITUDE} FROM EHR e CONTAINS COMPOSITION c \
                 CONTAINS OBSERVATION o"
            ),
            8,
        ),
    ] {
        let flat = row_set(&svc, &aql, None).await;
        assert_eq!(
            flat.len(),
            answered,
            "one row a trunk head's OBSERVATION: {aql}"
        );
        assert_eq!(row_set(&svc, &aql, Some(500)).await, flat, "{aql}");
    }
}

/// The aggregates of one path read its items once per row, and each answers
/// what it answers alone: `MIN` and `MAX` their extremes, `AVG` the sum over
/// the count (QUERY master03 §Aggregate functions).
#[tokio::test]
async fn aggregates_of_one_path_share_its_walk() {
    let from = format!("FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{OBS_ARCHETYPE}]");
    let together = format!("SELECT MIN({MAGNITUDE}), MAX({MAGNITUDE}), AVG({MAGNITUDE}) {from}");
    let sql = lowered(&together, None);
    assert_eq!(
        sql.matches("LATERAL((SELECT MIN(").count(),
        1,
        "one walk serves the three aggregates: {sql}"
    );
    assert!(
        !sql.contains("SELECT SUM("),
        "no aggregate walks the path again: {sql}"
    );

    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await.to_string();
    for (i, magnitude) in [120.0, 150.5, 90.0, 133.0].into_iter().enumerate() {
        create(
            &svc,
            &ehr,
            &composition(&format!("m {i}"), magnitude, false),
        )
        .await;
    }
    let one = |aql: String| {
        let svc = &svc;
        async move { rows(svc, &aql, None).await[0][0].clone() }
    };
    let row = rows(&svc, &together, None).await[0].clone();
    assert_eq!(row[0], one(format!("SELECT MIN({MAGNITUDE}) {from}")).await);
    assert_eq!(row[1], one(format!("SELECT MAX({MAGNITUDE}) {from}")).await);
    let sum = one(format!("SELECT SUM({MAGNITUDE}) {from}")).await;
    let count = one(format!("SELECT COUNT({MAGNITUDE}) {from}")).await;
    let mean = sum.as_f64().expect("a sum") / count.as_f64().expect("a count");
    let avg = row[2].as_f64().expect("a mean");
    assert!((avg - mean).abs() < 1e-9, "AVG {avg} is SUM / COUNT {mean}");
    assert!(
        (avg - 123.375).abs() < 1e-9,
        "AVG {avg} is the mean of the four"
    );
}
