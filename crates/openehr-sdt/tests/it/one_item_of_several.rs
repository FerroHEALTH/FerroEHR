// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! `ITEM_SINGLE.item` with two elements as its alternatives.
//!
//! The children of an attribute of one value are alternatives (AOM 1.4
//! `c_attribute.adoc`, `children`), so a record holds one of them, whatever the lower
//! limit of each.

use openehr_its::opt14::types::{CAttribute, CObject, CSingleAttribute};
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::{Value, json};

use super::allowed_instances::{baseline, repeated, with_named_events};
use super::renamed_nodes::{bounds, count_element, data, kinds, name_of};

/// An event whose data is an `ITEM_SINGLE` of "X" under `at0004` or "Y" under `second`,
/// each `1..1`.
fn either(second: &str) -> WebTemplate {
    repeated(|events| {
        events.children.truncate(1);
        let event = baseline(events);
        let name = name_of(&event.attributes);
        let [x, mut y] = ["X", "Y"].map(|text| count_element(&name, &[text], bounds(1, Some(1))));
        second.clone_into(&mut y.node_id);
        let Some(CObject::CComplexObject(single)) = data(event).first_mut() else {
            panic!("the fixture constrains the event's data");
        };
        "ITEM_SINGLE".clone_into(&mut single.rm_type_name);
        single.attributes = vec![CAttribute::CSingleAttribute(CSingleAttribute {
            rm_attribute_name: "item".to_owned(),
            existence: bounds(1, Some(1)),
            children: [x, y].map(CObject::CComplexObject).into(),
        })];
    })
}

/// What `wt` finds in a record whose event holds the element `name` under `id`.
fn found(wt: &WebTemplate, name: &str, id: &str, magnitude: i64) -> Vec<ValidationKind> {
    let element = json!({
        "_type": "ELEMENT",
        "archetype_node_id": id,
        "name": { "_type": "DV_TEXT", "value": name },
        "value": { "_type": "DV_COUNT", "magnitude": magnitude }
    });
    found_in(wt, Some(element))
}

/// What `wt` finds in a record whose event has `item`.
fn found_in(wt: &WebTemplate, item: Option<Value>) -> Vec<ValidationKind> {
    let mut record = with_named_events(wt, &["Baseline"]);
    if let Some(entries) = record.pointer_mut("/content").and_then(Value::as_array_mut) {
        entries.truncate(1);
    }
    let held = record.pointer_mut("/content/0/data/events/0/data");
    *held.unwrap_or_else(|| panic!("the example holds an event")) = json!({
        "_type": "ITEM_SINGLE",
        "archetype_node_id": "at0003",
        "name": { "_type": "DV_TEXT", "value": "Tree" }
    });
    if let (Some(item), Some(held)) = (item, record.pointer_mut("/content/0/data/events/0/data")) {
        held["item"] = item;
    }
    kinds(&record, wt)
}

/// Each alternative is enough, whether its id or its name tells it from the other.
#[test]
fn one_of_two_required_alternatives_is_enough() {
    for second in ["at0005", "at0004"] {
        let wt = either(second);
        assert_eq!(found(&wt, "X", "at0004", 1), [], "X beside {second}");
        assert_eq!(found(&wt, "Y", second, 1), [], "Y under {second}");
    }
}

/// The one that is there is held to its rules, and another is refused.
#[test]
fn the_alternative_that_is_there_is_checked() {
    let wt = either("at0005");
    assert_eq!(found(&wt, "X", "at0004", 99).len(), 1);
    assert!(found(&wt, "X", "at0099", 1).contains(&ValidationKind::Unexpected));
}

/// One of them has to be there where the attribute has to exist.
#[test]
fn none_of_the_alternatives_is_refused() {
    assert_ne!(found_in(&either("at0005"), None), []);
}
