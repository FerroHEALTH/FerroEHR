// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A comparison in a class-expression or node predicate answers as the same
//! comparison in `WHERE` (#5910), executed against a real PostgreSQL 19
//! (shared testkit harness).
//!
//! QUERY master03 §Standard predicate gives a predicate the operators of
//! §Comparison operators, so `ELEMENT el[value/magnitude > 1000]` compares
//! numbers, a date/time `value` compares instants, and a whole data value
//! compares with a literal of its own kind, never as text.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{create_ehr, observation_composition, uv};

const OBS: &str = "openEHR-EHR-OBSERVATION.minimal.v1";

/// The minimal observation composition named `name` holding `value` in its
/// one ELEMENT (`at0004`).
fn holding(name: &str, value: Value) -> Value {
    let mut c = observation_composition(name, 0.0);
    c["content"][0]["data"]["events"][0]["data"]["items"][0]["value"] = value;
    c
}

fn quantity(magnitude: f64) -> Value {
    json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "mm[Hg]" })
}

fn date_time(value: &str) -> Value {
    json!({ "_type": "DV_DATE_TIME", "value": value })
}

async fn seed(svc: &FerroEhrService, ehr: &EhrId, compositions: Vec<Value>) {
    for c in compositions {
        svc.create_composition(*ehr, uv(&c, "249", None))
            .await
            .unwrap_or_else(|e| panic!("create_composition: {e:?}"));
    }
}

fn request(ehr: &EhrId) -> AqlQueryRequest {
    AqlQueryRequest {
        ehr_ids: vec![*ehr],
        parameters: BTreeMap::new(),
        ..AqlQueryRequest::default()
    }
}

/// The composition names `aql` answers in its first column.
async fn names(svc: &FerroEhrService, ehr: &EhrId, aql: &str) -> BTreeSet<String> {
    let result = svc
        .execute_aql(aql, None, &request(ehr))
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"))
        .result_set
        .to_value()
        .unwrap();
    result["rows"]
        .as_array()
        .expect("rows array")
        .iter()
        .map(|row| row[0].as_str().expect("a name").to_owned())
        .collect()
}

/// The names `el[<predicate>]` selects and the names `WHERE el/<where>`
/// selects, for the same comparison.
async fn both(
    svc: &FerroEhrService,
    ehr: &EhrId,
    predicate: &str,
    condition: &str,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let from = format!("FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{OBS}]");
    let in_class = format!("SELECT c/name/value {from} CONTAINS ELEMENT el[{predicate}]");
    let in_where = format!("SELECT c/name/value {from} CONTAINS ELEMENT el WHERE el/{condition}");
    (
        names(svc, ehr, &in_class).await,
        names(svc, ehr, &in_where).await,
    )
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

/// A numeric leaf compares as a number in a class expression, as in `WHERE`
/// (the backlog report: `> 1000` kept 120, 80 and 5, `< 100` kept none).
#[tokio::test]
async fn a_magnitude_predicate_compares_numbers() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    seed(
        &svc,
        &ehr,
        vec![
            holding("q120", quantity(120.0)),
            holding("q80", quantity(80.0)),
            holding("q5", quantity(5.0)),
        ],
    )
    .await;
    let cases: [(&str, &[&str]); 6] = [
        ("value/magnitude > 1000", &[]),
        ("value/magnitude > 100", &["q120"]),
        ("value/magnitude < 100", &["q80", "q5"]),
        ("value/magnitude = 80", &["q80"]),
        ("value/magnitude >= 80", &["q120", "q80"]),
        ("value/magnitude != 5", &["q120", "q80"]),
    ];
    for (cond, want) in cases {
        let (in_class, in_where) = both(&svc, &ehr, cond, cond).await;
        assert_eq!(in_class, set(want), "el[{cond}]");
        assert_eq!(in_class, in_where, "el[{cond}] answers as WHERE el/{cond}");
    }
}

/// A whole date/time value compares as the instant it names, so an offset
/// that sorts after the bound as text is still before it in time.
#[tokio::test]
async fn a_date_time_predicate_compares_instants() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    seed(
        &svc,
        &ehr,
        vec![
            // 05:00Z, after the bound as text and before it in time
            holding("east", date_time("2020-06-01T10:00:00+05:00")),
            holding("utc", date_time("2020-06-01T07:00:00Z")),
        ],
    )
    .await;
    let cond = "value > '2020-06-01T06:00:00Z'";
    let (in_class, in_where) = both(&svc, &ehr, cond, cond).await;
    assert_eq!(in_class, set(&["utc"]), "el[{cond}]");
    assert_eq!(in_class, in_where, "el[{cond}] answers as WHERE el/{cond}");
}

/// A text leaf compares as text, and a whole data value with a literal of its own
/// kind alone (#5751), so a whole text with none: AQL is silent, and the answer
/// of the earlier candidates stays (#8495).
#[tokio::test]
async fn text_and_whole_value_predicates_answer_as_where() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    seed(
        &svc,
        &ehr,
        vec![
            holding("q120", quantity(120.0)),
            holding("q80", quantity(80.0)),
            holding("text", json!({ "_type": "DV_TEXT", "value": "Annotation" })),
        ],
    )
    .await;
    let cases: [(&str, &[&str]); 4] = [
        ("value/value = 'Annotation'", &["text"]),
        ("value/units = 'mm[Hg]'", &["q120", "q80"]),
        ("value > 100", &["q120"]),
        ("value = 'Annotation'", &[]),
    ];
    for (cond, want) in cases {
        let (in_class, in_where) = both(&svc, &ehr, cond, cond).await;
        assert_eq!(in_class, set(want), "el[{cond}]");
        assert_eq!(in_class, in_where, "el[{cond}] answers as WHERE el/{cond}");
    }
}

/// A predicate value the leaf's type cannot compare with is the caller's
/// `400`, as in `WHERE`, and so is a predicate path the RM does not define.
#[tokio::test]
async fn an_uncomparable_predicate_is_a_bad_request() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    seed(&svc, &ehr, vec![holding("q120", quantity(120.0))]).await;
    for predicate in ["value/magnitude = true", "value/no_such_attribute = 1"] {
        let aql = format!(
            "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c CONTAINS \
             OBSERVATION o[{OBS}] CONTAINS ELEMENT el[{predicate}]"
        );
        let err = svc
            .execute_aql(&aql, None, &request(&ehr))
            .await
            .expect_err("refused");
        assert!(
            matches!(&err, ServiceError::BadRequest(_)),
            "{predicate}: a typed 400, got {err:?}"
        );
    }
}

/// An `OR` in a class predicate answers as the same `OR` in `WHERE`, with
/// `AND` the tighter of the two (QUERY `AqlParser.g4`, `nodePredicate`;
/// #8249).
#[tokio::test]
async fn an_or_in_a_class_predicate_answers_as_where() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    seed(
        &svc,
        &ehr,
        vec![
            holding("q120", quantity(120.0)),
            holding("q80", quantity(80.0)),
            holding("q5", quantity(5.0)),
            holding("text", json!({ "_type": "DV_TEXT", "value": "Annotation" })),
        ],
    )
    .await;
    let cases: [(&str, &str, &[&str]); 5] = [
        (
            "value/magnitude = 120 OR value/magnitude = 5",
            "value/magnitude = 120 OR el/value/magnitude = 5",
            &["q120", "q5"],
        ),
        // A leaf the element has not leaves the other member to decide.
        (
            "value/value = 'Annotation' OR value/magnitude < 10",
            "value/value = 'Annotation' OR el/value/magnitude < 10",
            &["q5", "text"],
        ),
        // `a OR (b AND c)`, never `(a OR b) AND c`.
        (
            "value/magnitude = 120 OR value/magnitude < 100 AND value/magnitude > 50",
            "value/magnitude = 120 OR el/value/magnitude < 100 AND el/value/magnitude > 50",
            &["q120", "q80"],
        ),
        // `(a AND b) OR c`.
        (
            "value/magnitude < 100 AND value/magnitude > 50 OR value/magnitude = 120",
            "value/magnitude < 100 AND el/value/magnitude > 50 OR el/value/magnitude = 120",
            &["q120", "q80"],
        ),
        (
            "value/magnitude = 1 OR value/magnitude = 2",
            "value/magnitude = 1 OR el/value/magnitude = 2",
            &[],
        ),
    ];
    for (predicate, condition, want) in cases {
        let (in_class, in_where) = both(&svc, &ehr, predicate, condition).await;
        assert_eq!(in_class, set(want), "el[{predicate}]");
        assert_eq!(in_class, in_where, "el[{predicate}] answers as WHERE");
    }
}

/// An `OR` of codes, archetypes and names, and an `OR` on a path step: one
/// that is a node of its own and one below a node (#8249).
#[tokio::test]
async fn an_or_answers_over_codes_and_on_a_path_step() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    seed(
        &svc,
        &ehr,
        vec![
            holding("q120", quantity(120.0)),
            holding("q80", quantity(80.0)),
        ],
    )
    .await;
    let magnitude = "data/events/data/items";
    let cases: [(String, &[&str]); 6] = [
        (
            "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c CONTAINS \
             ELEMENT el[at0004 OR at9999]"
                .to_owned(),
            &["q120", "q80"],
        ),
        (
            "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c CONTAINS \
             ELEMENT el[at9998 OR at9999]"
                .to_owned(),
            &[],
        ),
        (
            format!(
                "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION \
                 o[{OBS} OR openEHR-EHR-OBSERVATION.absent.v1]"
            ),
            &["q120", "q80"],
        ),
        (
            "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c\
             [name/value = 'q80' OR name/value = 'q1']"
                .to_owned(),
            &["q80"],
        ),
        (
            format!(
                "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o \
                 WHERE o/{magnitude}[at9999 OR at0004 AND value/magnitude > 100]/value/magnitude > 1"
            ),
            &["q120"],
        ),
        // Two archetypes at once are none, where the last one used to win.
        (
            "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c CONTAINS \
             ELEMENT el[at9999 AND at0004]"
                .to_owned(),
            &[],
        ),
    ];
    for (aql, want) in cases {
        assert_eq!(names(&svc, &ehr, &aql).await, set(want), "{aql}");
    }
}

/// An `OR` in an `EHR` predicate names either EHR, and the request's own
/// scope still bounds the answer (#8249).
#[tokio::test]
async fn an_or_in_an_ehr_predicate_names_either_ehr() {
    let (_db, svc) = crate::fixtures::service().await;
    let mine = create_ehr(&svc).await;
    let other = create_ehr(&svc).await;
    let third = create_ehr(&svc).await;
    for (ehr, name) in [(&mine, "mine"), (&other, "other"), (&third, "third")] {
        seed(&svc, ehr, vec![holding(name, quantity(1.0))]).await;
    }
    let aql = format!(
        "SELECT c/name/value FROM EHR e[ehr_id/value = '{mine}' OR ehr_id/value = '{other}'] \
         CONTAINS COMPOSITION c"
    );
    let everywhere = svc
        .execute_aql(&aql, None, &AqlQueryRequest::default())
        .await
        .expect("the population query answers")
        .result_set
        .to_value()
        .unwrap();
    let found: BTreeSet<String> = everywhere["rows"]
        .as_array()
        .expect("rows array")
        .iter()
        .map(|row| row[0].as_str().expect("a name").to_owned())
        .collect();
    assert_eq!(found, set(&["mine", "other"]));
    assert_eq!(names(&svc, &mine, &aql).await, set(&["mine"]));
}
