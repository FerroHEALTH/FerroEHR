// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::expect_used, reason = "test assertions/fixtures")]
//! A draft is judged by the validation of a whole document.
//!
//! RM common master06 §Incomplete Content: "mandatory attributes may be absent.
//! Concretely, single-valued attributes may have null values and container
//! attributes may be empty", and "data may be missing, but it may not be wrong".

use openehr_base::validate::{Fault, InvariantViolation};
use openehr_its::wire_validate::{validate_rm_invariants_as, validate_rm_invariants_incomplete_as};
use serde_json::{Value, json};

use crate::rm_validation::{collect_nodes, corpus_files};

fn class_of(node: &Value) -> &str {
    node["_type"].as_str().expect("a class")
}

/// What a draft that holds `node` is refused for.
fn draft(node: &Value) -> Vec<InvariantViolation> {
    let mut out = Vec::new();
    validate_rm_invariants_incomplete_as(class_of(node), node, &mut out);
    out
}

/// What a whole document that holds `node` is refused for.
fn whole(node: &Value) -> Vec<InvariantViolation> {
    let mut out = Vec::new();
    validate_rm_invariants_as(class_of(node), node, &mut out);
    out
}

/// `node` without each of the attributes it states, one at a time.
fn each_lacking(node: &Value) -> impl Iterator<Item = (&String, Value)> {
    let members = node.as_object().expect("an object");
    let stated = members.keys().filter(|key| *key != "_type");
    stated.map(move |key| {
        let mut lacking = members.clone();
        lacking.remove(key);
        (key, Value::Object(lacking))
    })
}

/// The place of every value `node` states, at any depth, in document order.
fn places(node: &Value) -> Vec<String> {
    fn below(node: &Value, at: &str, out: &mut Vec<String>) {
        let mut visit = |key: &str, member: &Value| {
            let place = format!("{at}/{key}");
            out.push(place.clone());
            below(member, &place, out);
        };
        match node {
            Value::Object(members) => members
                .iter()
                .filter(|(key, _)| *key != "_type")
                .for_each(|(key, member)| visit(key, member)),
            Value::Array(items) => items
                .iter()
                .enumerate()
                .for_each(|(i, item)| visit(&i.to_string(), item)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    below(node, "", &mut out);
    out
}

/// `node` without the values at `places`, which are in document order.
fn without(node: &Value, places: &[&String]) -> Value {
    let mut lacking = node.clone();
    // The last goes first, so that no index before it moves.
    for place in places.iter().rev() {
        let (holder, key) = place.rsplit_once('/').expect("a pointer");
        match lacking.pointer_mut(holder) {
            Some(Value::Object(members)) => {
                members.remove(key);
            }
            Some(Value::Array(items)) => {
                items.remove(key.parse().expect("an index"));
            }
            _ => {}
        }
    }
    lacking
}

/// Asserts that `node` without any one or two of its values is refused for
/// nothing but `wrong`; with `sampled`, for that many drawn by a fixed seed.
fn dropping_adds_nothing(node: &Value, wrong: &[InvariantViolation], sampled: Option<usize>) {
    let places = places(node);
    let judge = |dropped: &[&String]| {
        for v in draft(&without(node, dropped)) {
            assert!(wrong.contains(&v), "without {dropped:?}: {v:?}, of {node}");
        }
    };
    let Some(sampled) = sampled else {
        for (i, first) in places.iter().enumerate() {
            judge(&[first]);
            for second in places.iter().skip(i + 1) {
                judge(&[first, second]);
            }
        }
        return;
    };
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut draw = || {
        // xorshift64: the same places on every run.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let bound = u64::try_from(places.len()).expect("a length");
        usize::try_from(seed.checked_rem(bound).unwrap_or(0)).expect("an index")
    };
    for _ in 0..sampled {
        let (a, b) = (draw(), draw());
        let dropped: Vec<&String> = places
            .iter()
            .enumerate()
            .filter(|(i, _)| *i == a || *i == b)
            .map(|(_, place)| place)
            .collect();
        judge(&dropped);
        judge(dropped.get(..1).unwrap_or_default());
    }
}

fn kg(magnitude: f64) -> Value {
    json!({ "_type": "DV_QUANTITY", "magnitude": magnitude, "units": "kg" })
}

/// `node` stating `value` for `attribute`.
fn with(mut node: Value, attribute: &str, value: Value) -> Value {
    let members = node.as_object_mut().expect("an object");
    members.insert(attribute.to_owned(), value);
    node
}

fn text(value: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

fn coded(value: &str, code: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": value, "defining_code": {
        "_type": "CODE_PHRASE", "code_string": code,
        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" } } })
}

fn interval(lower: &Value, upper: &Value) -> Value {
    json!({ "_type": "DV_INTERVAL", "lower": lower, "upper": upper,
        "lower_unbounded": false, "upper_unbounded": false,
        "lower_included": true, "upper_included": true })
}

/// A quantity of so many kg, whose normal range is 4 to 5 kg.
fn ranged(magnitude: f64, status: &str) -> Value {
    let range = interval(&kg(4.0), &kg(5.0));
    let status = json!({ "_type": "CODE_PHRASE", "code_string": status,
        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr_normal_statuses" } });
    with(
        with(kg(magnitude), "normal_range", range),
        "normal_status",
        status,
    )
}

/// A periodic history of one event, `minutes` past a whole period.
fn history(minutes: &str) -> Value {
    let at = |value: &str| json!({ "_type": "DV_DATE_TIME", "value": value });
    json!({ "_type": "HISTORY", "name": text("h"), "archetype_node_id": "at0001",
        "origin": at("2021-01-01T00:00:00"),
        "period": { "_type": "DV_DURATION", "value": "PT1H" },
        "events": [{ "_type": "POINT_EVENT", "name": text("e"), "archetype_node_id": "at0002",
            "time": at(&format!("2021-01-01T01:{minutes}:00")),
            "data": { "_type": "ITEM_TREE", "name": text("t"), "archetype_node_id": "at0003" } }] })
}

fn cell(name: &str, value: &Value) -> Value {
    json!({ "_type": "ELEMENT", "name": text(name), "archetype_node_id": "at0004",
        "value": value })
}

fn table(rows: &[&[Value]]) -> Value {
    let row = |cells: &&[Value]| {
        json!({ "_type": "CLUSTER", "name": text("1"), "archetype_node_id": "at0003",
            "items": cells })
    };
    json!({ "_type": "ITEM_TABLE", "name": text("t"), "archetype_node_id": "at0002",
        "rows": rows.iter().map(row).collect::<Vec<_>>() })
}

/// Whole objects, each with the invariant its values break, if any.
fn whole_objects() -> Vec<(Value, Option<&'static str>)> {
    let status = with(kg(5.0), "magnitude_status", json!("bogus"));
    let bounded = interval(&kg(1.0), &kg(5.0));
    let unbounded = with(bounded, "lower_unbounded", json!(true));
    let both = with(cell("e", &kg(1.0)), "null_flavour", coded("unknown", "253"));
    let nameless = with(cell("e", &kg(1.0)), "archetype_node_id", json!(""));
    let proportion = |denominator: f64| {
        json!({ "_type": "DV_PROPORTION", "numerator": 5.0, "denominator": denominator,
            "type": 2 })
    };
    let party = |kind: &str| {
        json!({ "_type": "PARTY_REF", "namespace": "local", "type": kind,
            "id": { "_type": "HIER_OBJECT_ID", "value": "3fa85f64-5717-4562-b3fc-2c963f66afa6" } })
    };
    let simple = |lower: &Value| {
        json!({ "_type": "REFERENCE_RANGE", "meaning": text("n"),
            "range": interval(lower, &kg(20.0)) })
    };
    let one = |value: &Value| cell("x", value);
    vec![
        (status, Some("Magnitude_status_valid")),
        (interval(&kg(5.0), &kg(2.0)), Some("Limits_consistent")),
        (interval(&kg(2.0), &kg(5.0)), None),
        (unbounded, Some("Lower_included_valid")),
        (both, Some("Inv_null_flavour_indicated")),
        (nameless, Some("Archetype_node_id_valid")),
        (proportion(50.0), Some("Percent_validity")),
        (proportion(100.0), None),
        (history("30"), Some("Period_consistency")),
        (history("00"), None),
        (
            ranged(9.0, "N"),
            Some("Normal_range_and_status_consistency"),
        ),
        (ranged(9.0, "H"), None),
        (ranged(3.0, "L"), None),
        (ranged(4.5, "N"), None),
        (party("BOGUS"), Some("Type_validity")),
        (party("PERSON"), None),
        (simple(&ranged(9.0, "H")), Some("Range_is_simple")),
        (simple(&kg(1.0)), None),
        (
            json!({ "_type": "DV_PARSABLE", "value": "x", "formalism": "" }),
            Some("Formalism_valid"),
        ),
        // DV_CODED_TEXT is a DV_TEXT, so a column of both is of one type.
        (
            table(&[&[one(&text("a"))], &[one(&coded("b", "at0005"))]]),
            None,
        ),
        // Two columns, of two types.
        (
            table(&[
                &[cell("a", &text("t")), cell("b", &kg(1.0))],
                &[cell("a", &text("u")), cell("b", &kg(2.0))],
            ]),
            None,
        ),
        (
            table(&[&[one(&text("a"))], &[one(&kg(1.0))]]),
            Some("Row_regularity"),
        ),
        (
            table(&[&[one(&kg(1.0))], &[cell("y", &kg(1.0))]]),
            Some("Row_regularity"),
        ),
    ]
}

/// For an object that lacks nothing a draft is refused for the wrong part of
/// what the whole document is refused for, and dropping any one or two of its
/// values, at any depth, adds nothing.
#[test]
fn a_draft_is_refused_for_the_wrong_part_and_no_more() {
    for (node, invariant) in whole_objects() {
        let found = whole(&node);
        let invariant_of = |v: &InvariantViolation| v.message.split(' ').nth(1).map(str::to_owned);
        let names: Vec<_> = found.iter().filter_map(invariant_of).collect();
        assert_eq!(names, Vec::from_iter(invariant), "{node}");
        let wrong: Vec<_> = found
            .into_iter()
            .filter(|v| v.fault == Fault::Wrong)
            .collect();
        assert_eq!(draft(&node), wrong, "{node}");
        dropping_adds_nothing(&node, &wrong, None);
    }
}

/// Every object of the corpus that is whole and right is so as a draft, and
/// without any one of its values, or two at any depth, too.
#[test]
fn no_right_object_is_refused_for_what_it_lacks() {
    let mut judged = 0usize;
    for path in corpus_files() {
        let read = std::fs::read_to_string(crate::common::twinned(&path));
        let Ok(doc) = serde_json::from_str::<Value>(&read.expect("read corpus file")) else {
            continue;
        };
        let mut nodes = Vec::new();
        collect_nodes(&doc, &mut nodes);
        for node in nodes {
            // Only what a versioned object holds is ever a draft.
            let held = openehr_rm::v1_2::model::class(class_of(node)).is_some_and(|class| {
                !["change_control", "ehr_extract", "resource"]
                    .iter()
                    .any(|package| class.package.contains(package))
            });
            if !held || !whole(node).is_empty() {
                continue;
            }
            assert!(draft(node).is_empty(), "{node}");
            for (key, lacking) in each_lacking(node) {
                let found = draft(&lacking);
                assert!(found.is_empty(), "without {key}: {found:?} in {lacking}");
            }
            dropping_adds_nothing(node, &[], Some(4));
            judged += 1;
        }
    }
    assert!(judged > 1000, "the corpus was read: {judged}");
}

/// A wrong value is refused beside a missing one, whatever else is missing.
#[test]
fn a_wrong_value_is_wrong_beside_a_missing_one() {
    for (node, invariant) in [
        (
            json!({ "_type": "DV_QUANTITY", "magnitude": 5, "magnitude_status": "bogus" }),
            "Magnitude_status_valid",
        ),
        (
            json!({ "_type": "DV_INTERVAL", "lower": kg(5.0), "upper": kg(2.0) }),
            "Limits_consistent",
        ),
        (
            json!({ "_type": "DV_INTERVAL", "lower_unbounded": true, "lower_included": true }),
            "Lower_included_valid",
        ),
        (
            json!({ "_type": "ELEMENT", "archetype_node_id": "at0001", "value": kg(1.0),
                "null_flavour": { "_type": "DV_CODED_TEXT", "value": "unknown" } }),
            "Inv_null_flavour_indicated",
        ),
        (
            json!({ "_type": "CLUSTER", "archetype_node_id": "" }),
            "Archetype_node_id_valid",
        ),
        (
            json!({ "_type": "DV_PROPORTION", "type": 2, "denominator": 50.0 }),
            "Percent_validity",
        ),
        (
            json!({ "_type": "PARTY_REF", "namespace": "local", "type": "BOGUS" }),
            "Type_validity",
        ),
        (
            json!({ "_type": "DV_PARSABLE", "formalism": "" }),
            "Formalism_valid",
        ),
    ] {
        let found = draft(&node);
        assert_eq!(found.len(), 1, "{node}: {found:?}");
        assert!(
            found.iter().all(|v| v.message.contains(invariant)),
            "{found:?}"
        );
    }
}

/// An object that lacks something is not refused for it, whether or not another
/// of its values is missing.
#[test]
fn what_is_missing_is_not_refused() {
    let named = |ty: &str| json!({ "_type": ty, "name": text("n"), "archetype_node_id": "at0001" });
    for node in [
        with(named("SECTION"), "items", json!([])),
        with(named("CLUSTER"), "items", json!([])),
        with(named("SECTION"), "links", json!([])),
        named("ELEMENT"),
        named("HISTORY"),
        named("OBSERVATION"),
        with(named("ELEMENT"), "value", Value::Null),
        json!({ "_type": "PARTY_IDENTIFIED", "identifiers": [] }),
        json!({ "_type": "DV_MULTIMEDIA", "size": 0 }),
        json!({ "_type": "DV_QUANTITY", "magnitude": 5 }),
        json!({ "_type": "DV_INTERVAL", "lower": kg(5.0) }),
        json!({ "_type": "DV_INTERVAL", "lower": kg(5.0),
            "upper": { "_type": "DV_QUANTITY", "magnitude": 2.0 } }),
        json!({ "_type": "DV_PROPORTION", "type": 2, "numerator": 5.0 }),
        json!({ "_type": "DV_PROPORTION", "numerator": 1.5, "denominator": 3.0 }),
        json!({ "_type": "DV_TEXT" }),
        json!({ "_type": "OBJECT_VERSION_ID", "value": null }),
        json!({ "_type": "PARTY_REF", "namespace": "local" }),
        json!({ "_type": "ITEM_TABLE", "rows": [
            { "items": [{ "_type": "ELEMENT" }] }, { "items": [] }] }),
    ] {
        assert!(draft(&node).is_empty(), "{node}: {:?}", draft(&node));
        for (key, lacking) in each_lacking(&node) {
            let found = draft(&lacking);
            assert!(found.is_empty(), "without {key}: {found:?} in {lacking}");
        }
    }
}

/// What stands for a missing value is never refused itself, by an invariant or
/// by the grammar an identifier is read by (BASE master05 §Syntaxes).
#[test]
fn no_stand_in_is_refused() {
    use openehr_rm::v1_2::model::{class, descendants};
    use openehr_rm::v1_2::validate::incomplete::completed;

    let roots = ["DATA_VALUE", "OBJECT_ID", "OBJECT_REF", "UID"];
    let classes = roots.iter().flat_map(|root| descendants(root));
    let concrete = |name: &&&str| class(name).is_some_and(|class| !class.is_abstract);
    for ty in classes.filter(concrete).chain(&["VERSION_TREE_ID"]) {
        let found = whole(&completed(ty, &json!({ "_type": ty })));
        let wrong: Vec<_> = found.iter().filter(|v| v.fault == Fault::Wrong).collect();
        assert!(wrong.is_empty(), "{ty}: {wrong:?}");
    }
    for id in ["HIER_OBJECT_ID", "OBJECT_VERSION_ID", "ARCHETYPE_ID"] {
        let node = json!({ "_type": "PARTY_REF", "namespace": "local", "type": "PERSON",
            "id": { "_type": id } });
        assert!(draft(&node).is_empty(), "{id}: {:?}", draft(&node));
    }
}

/// A member of the wrong kind is refused beside a missing one.
#[test]
fn a_wrong_kind_is_refused_in_a_draft() {
    for node in [
        json!({ "_type": "DV_QUANTITY", "magnitude": "many" }),
        json!({ "_type": "ELEMENT", "archetype_node_id": "at0002", "name": kg(1.0) }),
        json!({ "_type": "CLUSTER", "archetype_node_id": "at0001", "items": 7 }),
        json!({ "_type": "DV_QUANTITY", "magnitude": 5, "normal_status": 5 }),
        json!({ "_type": "ELEMENT", "value": { "value": "no class" } }),
        json!({ "_type": "ELEMENT", "foo": null }),
    ] {
        assert!(!draft(&node).is_empty(), "{node}");
    }
}

/// LOCATABLE `Archetyped_valid`: a node with a term code has no
/// `archetype_details`, so nothing that is missing makes a COMPOSITION with one
/// an archetype root.
#[test]
fn a_composition_with_a_term_code_is_wrong_in_a_draft() {
    for (node_id, refused) in [("at0000", true), ("openEHR-EHR-COMPOSITION.form.v1", false)] {
        let form = json!({ "_type": "COMPOSITION", "archetype_node_id": node_id });
        let found = draft(&form);
        let rootless = |v: &InvariantViolation| v.message.contains("Is_archetype_root");
        assert_eq!(found.iter().any(rootless), refused, "{node_id}: {found:?}");
    }
}

/// Rows that each lack a cell are regular once they are filled in.
#[test]
fn rows_that_lack_cells_are_not_refused() {
    let (a, b) = (cell("a", &text("t")), cell("b", &kg(1.0)));
    for rows in [
        table(&[&[a.clone(), b.clone()], std::slice::from_ref(&b)]),
        table(&[std::slice::from_ref(&a), std::slice::from_ref(&b)]),
    ] {
        assert!(!whole(&rows).is_empty(), "a complete {rows} is refused");
        assert!(draft(&rows).is_empty(), "{:?}", draft(&rows));
    }
}
