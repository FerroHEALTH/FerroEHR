// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A list inside one entry answers a row per element (#8439), executed
//! against a real PostgreSQL 19 (shared testkit harness).
//!
//! QUERY master03 §Identified Paths does not say how many rows a path through
//! such a list answers, nor §WHERE which element a condition reads: the grain
//! is our own design (#8439), the one a list of structure nodes has. Paths
//! over one list read one element, two lists answer their product, and an
//! empty list answers one row with a `null` cell.

use serde_json::{Value, json};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{create_ehr, observation_composition, uv};

/// The list the cases read, of a surgeon (two identifiers), an anaesthetist
/// (one) and a nurse (none).
const P: &str = "c/context/participations";

fn participation(function: &str, name: &str, ids: &[&str]) -> Value {
    let mut performer = json!({ "_type": "PARTY_IDENTIFIED", "name": name });
    if !ids.is_empty() {
        performer["identifiers"] = ids
            .iter()
            .map(|id| json!({ "_type": "DV_IDENTIFIER", "id": id }))
            .collect();
    }
    json!({
        "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": function },
        "performer": performer
    })
}

fn link(target: &str) -> Value {
    json!({
        "_type": "LINK",
        "meaning": { "_type": "DV_TEXT", "value": "issue" },
        "type": { "_type": "DV_TEXT", "value": "clinical" },
        "target": { "_type": "DV_EHR_URI", "value": target }
    })
}

/// One composition with the three participations and two links, in one EHR.
async fn seeded() -> (testkit::TestDb, FerroEhrService, EhrId) {
    let (db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    let mut c = observation_composition("visit", 1.0);
    c["context"]["participations"] = json!([
        participation("surgeon", "Dr A", &["A1", "A2"]),
        participation("anaesthetist", "Dr B", &["B1"]),
        participation("nurse", "Dr C", &[]),
    ]);
    c["links"] = json!([link("ehr://x/1"), link("ehr://x/2")]);
    svc.create_composition(ehr, uv(&c, "249", None))
        .await
        .expect("the composition");
    (db, svc, ehr)
}

/// The rows of `SELECT {select} FROM … {tail}`, as answered.
async fn rows(svc: &FerroEhrService, ehr: &EhrId, select: &str, tail: &str) -> Vec<Value> {
    let aql = format!("SELECT {select} FROM EHR e CONTAINS COMPOSITION c {tail}");
    let request = AqlQueryRequest {
        ehr_ids: vec![*ehr],
        ..AqlQueryRequest::default()
    };
    let result = svc
        .execute_aql(&aql, None, &request)
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e:?}"));
    result.result_set.to_value().expect("a result set")["rows"]
        .as_array()
        .expect("rows")
        .clone()
}

/// [`rows`] in the order of their JSON text, for a query without `ORDER BY`.
async fn any_order(svc: &FerroEhrService, ehr: &EhrId, select: &str, tail: &str) -> Value {
    let mut found = rows(svc, ehr, select, tail).await;
    found.sort_by_key(Value::to_string);
    Value::from(found)
}

#[tokio::test]
async fn paths_over_one_list_read_one_element() {
    let (_db, svc, ehr) = seeded().await;
    let pair = format!("{P}/performer/name, {P}/function/value");
    assert_eq!(
        any_order(&svc, &ehr, &pair, "").await,
        json!([
            ["Dr A", "surgeon"],
            ["Dr B", "anaesthetist"],
            ["Dr C", "nurse"]
        ])
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &format!("{P}/function/value, {P}/function/value"),
            ""
        )
        .await,
        json!([
            ["anaesthetist", "anaesthetist"],
            ["nurse", "nurse"],
            ["surgeon", "surgeon"]
        ]),
        "one path used twice"
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &format!("LENGTH({P}/function/value), {P}/function/value"),
            ""
        )
        .await,
        json!([[12, "anaesthetist"], [5, "nurse"], [7, "surgeon"]]),
        "a function argument"
    );
}

#[tokio::test]
async fn a_condition_and_a_cell_read_one_element() {
    let (_db, svc, ehr) = seeded().await;
    let name = format!("{P}/performer/name");
    for (condition, expected) in [
        (format!("{P}/function/value = 'surgeon'"), json!([["Dr A"]])),
        (
            format!("{P}/function/value != 'surgeon'"),
            json!([["Dr B"], ["Dr C"]]),
        ),
        (
            format!("NOT ({P}/function/value = 'surgeon')"),
            json!([["Dr B"], ["Dr C"]]),
        ),
        (
            format!("EXISTS {P}/performer/identifiers"),
            json!([["Dr A"], ["Dr B"]]),
        ),
        (
            format!("NOT EXISTS {P}/performer/identifiers"),
            json!([["Dr C"]]),
        ),
        (
            "c/links/target/value = 'ehr://x/2'".to_owned(),
            json!([["Dr A"], ["Dr B"], ["Dr C"]]),
        ),
    ] {
        assert_eq!(
            any_order(&svc, &ehr, &name, &format!("WHERE {condition}")).await,
            expected,
            "{condition}"
        );
    }
}

/// A condition over a list the SELECT does not read adds no row, and its tests
/// hold for one element together.
#[tokio::test]
async fn a_condition_over_an_unselected_list_adds_no_row() {
    let (_db, svc, ehr) = seeded().await;
    let both = |name: &str| {
        format!("WHERE {P}/function/value = 'surgeon' AND {P}/performer/name = '{name}'")
    };
    assert_eq!(
        any_order(&svc, &ehr, "c/name/value", &both("Dr A")).await,
        json!([["visit"]])
    );
    assert_eq!(
        any_order(&svc, &ehr, "c/name/value", &both("Dr B")).await,
        json!([]),
        "the surgeon is not Dr B"
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            "c/name/value",
            &format!("WHERE {P}/function/value != 'surgeon'")
        )
        .await,
        json!([["visit"]])
    );
    // No participation is a surgeon: a predicate on the step, under NOT EXISTS.
    for (function, expected) in [("surgeon", json!([])), ("midwife", json!([["visit"]]))] {
        assert_eq!(
            any_order(
                &svc,
                &ehr,
                "c/name/value",
                &format!("WHERE NOT EXISTS {P}[function/value = '{function}']")
            )
            .await,
            expected,
            "{function}"
        );
    }
}

#[tokio::test]
async fn two_lists_and_a_list_in_a_list() {
    let (_db, svc, ehr) = seeded().await;
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &format!("{P}/performer/name, c/links/target/value"),
            &format!("WHERE {P}/function/value != 'nurse'")
        )
        .await,
        json!([
            ["Dr A", "ehr://x/1"],
            ["Dr A", "ehr://x/2"],
            ["Dr B", "ehr://x/1"],
            ["Dr B", "ehr://x/2"]
        ])
    );
    let nested = format!("{P}/performer/name, {P}/performer/identifiers/id");
    assert_eq!(
        any_order(&svc, &ehr, &nested, "").await,
        json!([
            ["Dr A", "A1"],
            ["Dr A", "A2"],
            ["Dr B", "B1"],
            ["Dr C", null]
        ])
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &nested,
            &format!("WHERE {P}/performer/identifiers/id = 'A2'")
        )
        .await,
        json!([["Dr A", "A2"]])
    );
    assert_eq!(
        any_order(
            &svc,
            &ehr,
            &format!(
                "{P}[function/value = 'surgeon']/performer/name, \
                 {P}[function/value = 'nurse']/performer/name"
            ),
            ""
        )
        .await,
        json!([["Dr A", "Dr C"]]),
        "steps with other predicates are other lists"
    );
}

#[tokio::test]
async fn a_whole_element_is_a_cell() {
    let (_db, svc, ehr) = seeded().await;
    let found = rows(&svc, &ehr, P, &format!("WHERE {P}/performer/name = 'Dr C'")).await;
    assert_eq!(found, [json!([participation("nurse", "Dr C", &[])])]);
}

/// An aggregate counts the elements the condition keeps.
#[tokio::test]
async fn an_aggregate_reads_the_elements_the_condition_keeps() {
    let (_db, svc, ehr) = seeded().await;
    for (select, condition, expected) in [
        (format!("COUNT({P})"), String::new(), json!(3)),
        (
            format!("COUNT({P}/performer/identifiers)"),
            String::new(),
            json!(3),
        ),
        (
            format!("COUNT({P}/performer/name)"),
            format!("WHERE {P}/function/value = 'surgeon'"),
            json!(1),
        ),
        (
            format!("COUNT(DISTINCT {P}/performer/name)"),
            format!("WHERE {P}/function/value != 'surgeon'"),
            json!(2),
        ),
        (
            format!("MAX({P}/performer/name)"),
            format!("WHERE {P}/function/value != 'nurse'"),
            json!("Dr B"),
        ),
        (
            "COUNT(*)".to_owned(),
            format!("WHERE {P}/function/value != 'nurse'"),
            json!(1),
        ),
    ] {
        assert_eq!(
            rows(&svc, &ehr, &select, &condition).await,
            [json!([expected])],
            "{select} {condition}"
        );
    }
}

#[tokio::test]
async fn distinct_order_and_page_apply_to_the_rows() {
    let (_db, svc, ehr) = seeded().await;
    assert_eq!(
        rows(&svc, &ehr, "DISTINCT c/links/type/value", "").await,
        [json!(["clinical"])]
    );
    let name = format!("{P}/performer/name");
    let by_name = format!("ORDER BY {name} DESC");
    assert_eq!(
        rows(&svc, &ehr, &name, &by_name).await,
        [json!(["Dr C"]), json!(["Dr B"]), json!(["Dr A"])]
    );
    assert_eq!(
        rows(&svc, &ehr, &name, &format!("{by_name} LIMIT 1 OFFSET 1")).await,
        [json!(["Dr B"])]
    );
    assert_eq!(
        rows(&svc, &ehr, &format!("{P}/function/value"), &by_name).await,
        [
            json!(["nurse"]),
            json!(["anaesthetist"]),
            json!(["surgeon"])
        ],
        "the sort key is of the element the row shows"
    );
    assert_eq!(
        rows(&svc, &ehr, "c/name/value", &by_name).await,
        [json!(["visit"])],
        "a sort key over an unselected list adds no row"
    );
}

#[tokio::test]
async fn an_empty_list_is_one_row_with_an_empty_cell() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    svc.create_composition(ehr, uv(&observation_composition("bare", 1.0), "249", None))
        .await
        .expect("the composition");
    assert_eq!(
        rows(&svc, &ehr, "c/name/value, c/links/target/value", "").await,
        [json!(["bare", null])]
    );
    assert!(
        rows(
            &svc,
            &ehr,
            "c/name/value",
            "WHERE c/links/target/value != 'ehr://x/1'"
        )
        .await
        .is_empty(),
        "a condition on no element is unknown"
    );
}

/// The visit of [`seeded`] with a reference behind its surgeon, an audit of its
/// source, reference ranges on its reading and participations in its entry.
fn asked_of() -> Value {
    let mut c = observation_composition("visit", 1.0);
    let mut surgeon = participation("surgeon", "Dr A", &["A1", "A2"]);
    surgeon["performer"]["external_ref"] = json!({
        "_type": "PARTY_REF", "namespace": "demographic", "type": "PERSON",
        "id": { "_type": "HIER_OBJECT_ID", "value": "6f1c2d3e-4b5a-4c6d-8e7f-90a1b2c3d4e5" }
    });
    c["context"]["participations"] = json!([
        surgeon,
        participation("anaesthetist", "Dr B", &["B1"]),
        participation("nurse", "Dr C", &[]),
    ]);
    c["links"] = json!([link("ehr://x/1"), link("ehr://x/2")]);
    c["feeder_audit"] = json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": {
            "_type": "FEEDER_AUDIT_DETAILS", "system_id": "source",
            "time": { "_type": "DV_DATE_TIME", "value": "2024-05-06T07:08:09Z" }
        }
    });
    let range = |meaning: &str, upper: f64| {
        json!({
            "_type": "REFERENCE_RANGE",
            "meaning": { "_type": "DV_TEXT", "value": meaning },
            "range": {
                "_type": "DV_INTERVAL",
                "upper": { "_type": "DV_QUANTITY", "magnitude": upper, "units": "mm[Hg]" },
                "lower_unbounded": true, "upper_unbounded": false,
                "lower_included": false, "upper_included": true
            }
        })
    };
    c["content"][0]["data"]["events"][0]["data"]["items"][0]["value"]["other_reference_ranges"] =
        json!([range("high", 9.0), range("critical", 20.0)]);
    c["content"][0]["other_participations"] = json!([
        participation("scribe", "Dr D", &[]),
        participation("observer", "Dr E", &[]),
    ]);
    c
}

/// A predicate on a step asks of one element whether it meets the comparisons,
/// and `NOT EXISTS` whether none does (QUERY master03 §Predicates, §EXISTS;
/// `AqlParser.g4`, `pathPart`, `nodePredicate`), for every kind of leaf and
/// list, in the flat and in the streaming statement.
#[tokio::test]
async fn exists_with_a_predicate_asks_of_one_element() {
    const RANGES: &str = "o/data/events/data/items/value/other_reference_ranges";
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    svc.create_composition(ehr, uv(&asked_of(), "249", None))
        .await
        .expect("the composition");
    let id = "performer/external_ref/id/value";
    let known = "6f1c2d3e-4b5a-4c6d-8e7f-90a1b2c3d4e5";
    for (path, held) in [
        (format!("{P}[function/value = 'surgeon']"), true),
        (format!("{P}[function/value = 'midwife']"), false),
        (format!("{P}[function/value != 'surgeon']"), true),
        (format!("{P}[performer/name >= 'Dr C']"), true),
        (format!("{P}[performer/name > 'Dr C']"), false),
        (
            format!("{P}[function/value = 'surgeon' AND performer/name = 'Dr A']"),
            true,
        ),
        (
            format!("{P}[function/value = 'surgeon' AND performer/name = 'Dr B']"),
            false,
        ),
        (
            format!("{P}[function/value = 'midwife' OR function/value = 'nurse']"),
            true,
        ),
        // The value of an OBJECT_ID, whose subtypes type it differently.
        (format!("{P}[{id} = '{known}']"), true),
        (format!("{P}[{id} != '{known}']"), false),
        (
            format!("{P}[{id} = '{known}' AND function/value = 'nurse']"),
            false,
        ),
        (
            format!("{P}[{id} = 'other' OR function/value = 'nurse']"),
            true,
        ),
        // A list below a list, in the path and in the predicate.
        (format!("{P}/performer/identifiers[id = 'B1']"), true),
        (
            format!("{P}[function/value = 'surgeon']/performer/identifiers[id = 'A2']"),
            true,
        ),
        (
            format!("{P}[function/value = 'surgeon']/performer/identifiers[id = 'B1']"),
            false,
        ),
        (
            format!("{P}[{id} = '{known}']/performer/identifiers[id = 'A2']"),
            true,
        ),
        (format!("{P}[performer/identifiers/id = 'A2']"), true),
        (format!("{P}[performer/identifiers/id = 'C1']"), false),
        ("c/links[target/value = 'ehr://x/2']".to_owned(), true),
        ("c/links[target/value = 'ehr://x/3']".to_owned(), false),
        // A date and time, on a step to one object.
        (
            "c/feeder_audit/originating_system_audit[time/value > '2024-05-06']/system_id"
                .to_owned(),
            true,
        ),
        (
            "c/feeder_audit/originating_system_audit[time/value > '2024-05-07']/system_id"
                .to_owned(),
            false,
        ),
        // A number of one of the ordered types a range may hold.
        (format!("{RANGES}[range/upper/magnitude > 10]"), true),
        (format!("{RANGES}[range/upper/magnitude > 20]"), false),
        (
            format!("{RANGES}[meaning/value = 'high' AND range/upper/magnitude > 10]"),
            false,
        ),
        // A list of nodes, and a list inside one of them.
        (
            "c/content[name/value = 'none of that name']".to_owned(),
            false,
        ),
        (
            "c/content[other_participations/function/value = 'observer']".to_owned(),
            true,
        ),
        (
            "c/content[other_participations/function/value = 'surgeon']".to_owned(),
            false,
        ),
    ] {
        for (condition, kept) in [
            (format!("EXISTS {path}"), held),
            (format!("NOT EXISTS {path}"), !held),
        ] {
            for page in ["", "LIMIT 10"] {
                let tail = format!("CONTAINS OBSERVATION o WHERE {condition} {page}");
                let found = rows(&svc, &ehr, "c/name/value", &tail).await;
                assert_eq!(found.len(), usize::from(kept), "{condition} {page}");
            }
        }
    }
}

/// A step with a predicate selects the elements it holds for, an empty cell
/// when it holds for none, and a sort key reads the first of them.
#[tokio::test]
async fn a_cell_reads_the_elements_a_predicate_holds_for() {
    let (_db, svc) = crate::fixtures::service().await;
    let ehr = create_ehr(&svc).await;
    svc.create_composition(ehr, uv(&asked_of(), "249", None))
        .await
        .expect("the composition");
    let known = "performer/external_ref/id/value = '6f1c2d3e-4b5a-4c6d-8e7f-90a1b2c3d4e5'";
    let audit = "c/feeder_audit/originating_system_audit";
    for (select, expected) in [
        (format!("{P}[{known}]/performer/name"), json!([["Dr A"]])),
        (
            format!("{P}[{known}]/performer/identifiers/id"),
            json!([["A1"], ["A2"]]),
        ),
        (
            format!("{P}[{known} AND function/value = 'nurse']/performer/name"),
            json!([[null]]),
        ),
        (format!("COUNT({P}[{known}])"), json!([[1]])),
        (
            format!("{audit}[time/value > '2024-05-06']/system_id"),
            json!([["source"]]),
        ),
        (
            format!("{audit}[time/value > '2024-05-07']/system_id"),
            json!([[null]]),
        ),
    ] {
        for page in ["", "LIMIT 10"] {
            assert_eq!(
                any_order(&svc, &ehr, &select, page).await,
                expected,
                "{select} {page}"
            );
        }
    }
    let sorted = format!("ORDER BY {P}[{known}]/performer/name");
    assert_eq!(
        rows(&svc, &ehr, "c/name/value", &sorted).await,
        [json!(["visit"])]
    );
}

/// Every condition of a list the book recommends, in one place: some element,
/// none, one element that meets two tests, and every element.
#[tokio::test]
async fn the_forms_the_book_recommends_answer_what_it_says() {
    let (_db, svc, ehr) = seeded().await;
    let function = format!("{P}/function/value");
    for (condition, kept) in [
        (format!("{function} = 'surgeon'"), true),
        (format!("NOT ({function} = 'surgeon')"), true),
        (format!("{function} != 'surgeon'"), true),
        (format!("NOT EXISTS {P}[function/value = 'surgeon']"), false),
        (format!("NOT EXISTS {P}[function/value = 'midwife']"), true),
        (
            format!("NOT EXISTS {P}[function/value != 'surgeon']"),
            false,
        ),
        (
            "NOT EXISTS c/links[type/value != 'clinical']".to_owned(),
            true,
        ),
        (
            "NOT EXISTS c/links[target/value = 'ehr://x/1']".to_owned(),
            false,
        ),
        (
            "NOT EXISTS c/links[target/value = 'ehr://x/9']".to_owned(),
            true,
        ),
        ("NOT (c/links/target/value = 'ehr://x/1')".to_owned(), true),
        (
            "NOT EXISTS c/links[target/value = 'ehr://x/9'] AND EXISTS c/links".to_owned(),
            true,
        ),
        (
            format!("EXISTS {P}[function/value = 'surgeon' AND performer/name = 'Dr B']"),
            false,
        ),
        (
            format!("EXISTS {P}[function/value = 'surgeon']/performer/identifiers[id = 'A2']"),
            true,
        ),
    ] {
        let found = rows(&svc, &ehr, "c/name/value", &format!("WHERE {condition}")).await;
        assert_eq!(found.len(), usize::from(kept), "{condition}");
    }
}

/// What the grammar gives a predicate no form for is refused, and the refusal
/// says how to write it (QUERY `AqlParser.g4`, `nodePredicate`).
#[tokio::test]
async fn a_predicate_the_grammar_leaves_out_is_refused_with_the_form_to_write() {
    let (_db, svc, _ehr) = seeded().await;
    for (predicate, said) in [
        ("function/value LIKE 'sur*'", "test the path in WHERE"),
        ("function/value matches {'a', 'b'}", "[a = 'x' OR a = 'y']"),
        ("function/value matches {/sur.*/}", "LIKE"),
        (
            "performer/identifiers[id = 'A1']/type = 'x'",
            "EXISTS list/inner",
        ),
    ] {
        let aql = format!(
            "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c WHERE EXISTS {P}[{predicate}]"
        );
        let refused = svc
            .execute_aql(&aql, None, &AqlQueryRequest::default())
            .await
            .expect_err("a refusal");
        let text = refused.to_string();
        assert!(text.contains(said), "{predicate}: {text}");
    }
}
