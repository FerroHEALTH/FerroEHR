// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! An attribute of one value with several objects or slots as its alternatives.
//!
//! The children of an attribute of one value are alternatives (AOM 1.4
//! `c_attribute.adoc`, `children`), so a record holds one of them, whatever the lower
//! limit of each.

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_its::json::from_canonical_value;
use openehr_its::opt14::types::{ArchetypeSlot, CAttribute, CObject, CSingleAttribute};
use openehr_rm::v1_2::data_structures::item_structure::item_single::ItemSingle;
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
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
    assert_eq!(
        found_in(&either("at0005"), None),
        [ValidationKind::Required]
    );
}

/// An open slot of `rm_type` that is to be filled once.
fn slot(rm_type: &str) -> CObject {
    CObject::ArchetypeSlot(ArchetypeSlot {
        rm_type_name: rm_type.to_owned(),
        occurrences: bounds(1, Some(1)),
        node_id: "at0009".to_owned(),
        includes: Vec::new(),
        excludes: Vec::new(),
    })
}

/// An event whose data has to be there and is what one of `others` admits, or, with
/// `tree`, the tree of the fixture.
fn data_of(tree: bool, others: &[&str]) -> WebTemplate {
    repeated(|events| {
        events.children.truncate(1);
        let event = baseline(events);
        for attribute in &mut event.attributes {
            if let CAttribute::CSingleAttribute(data) = attribute
                && data.rm_attribute_name == "data"
            {
                data.existence = bounds(1, Some(1));
            }
        }
        let objects = data(event);
        objects.retain(|_| tree);
        objects.extend(others.iter().map(|rm_type| slot(rm_type)));
    })
}

/// What `wt` finds in a record whose event has `held` for its data.
fn found_as_data(wt: &WebTemplate, held: Option<Value>) -> Vec<ValidationKind> {
    let mut record = with_named_events(&data_of(true, &[]), &["Baseline"]);
    if let Some(entries) = record.pointer_mut("/content").and_then(Value::as_array_mut) {
        entries.truncate(1);
    }
    let event = record.pointer_mut("/content/0/data/events/0");
    let event = event.and_then(Value::as_object_mut);
    let event = event.unwrap_or_else(|| panic!("the example holds an event"));
    match held {
        Some(held) => event.insert("data".to_owned(), held),
        None => event.remove("data"),
    };
    kinds(&record, wt)
}

/// A structure of `rm_type` that is an archetype of its own.
fn filler(rm_type: &str) -> Value {
    let id = format!("openEHR-EHR-{rm_type}.other.v1");
    json!({
        "_type": rm_type,
        "archetype_node_id": id,
        "name": { "_type": "DV_TEXT", "value": "Other" },
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": id },
            "rm_version": "1.1.0"
        }
    })
}

/// A slot beside an object is an alternative as well: neither is asked for where the
/// other is there.
#[test]
fn a_required_slot_beside_an_object_is_an_alternative() {
    let wt = data_of(true, &["ITEM_LIST"]);
    let tree = json!({
        "_type": "ITEM_TREE",
        "archetype_node_id": "at0003",
        "name": { "_type": "DV_TEXT", "value": "Tree" }
    });
    let of_the_object = found_as_data(&data_of(true, &[]), Some(tree.clone()));
    assert_eq!(found_as_data(&wt, Some(tree)), of_the_object);
    assert_eq!(found_as_data(&wt, Some(filler("ITEM_LIST"))), []);
    assert_eq!(
        found_as_data(&wt, Some(filler("ITEM_TABLE"))),
        [ValidationKind::Unexpected]
    );
    assert_eq!(found_as_data(&wt, None), [ValidationKind::Required]);
}

/// One of two slots is enough, and one alone has to be filled.
#[test]
fn one_of_two_required_slots_is_enough() {
    let wt = data_of(false, &["ITEM_LIST", "ITEM_TABLE"]);
    for rm_type in ["ITEM_LIST", "ITEM_TABLE"] {
        assert_eq!(found_as_data(&wt, Some(filler(rm_type))), [], "{rm_type}");
    }
    assert_eq!(found_as_data(&wt, None), [ValidationKind::Required]);
    let alone = data_of(false, &["ITEM_LIST"]);
    assert_eq!(found_as_data(&alone, Some(filler("ITEM_LIST"))), []);
    assert_ne!(found_as_data(&alone, Some(filler("ITEM_TABLE"))), []);
}

const ADL2: &str = "\
archetype (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-COMPOSITION.alternatives.v1.0.0

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >

definition
    COMPOSITION[at0000] matches {
        content matches {
            EVALUATION[at0001] matches {
                data matches {
                    ITEM_SINGLE[at0002] matches {
                        item matches {
                            ELEMENT[at0003] occurrences matches {1..1}
                            ELEMENT[at0004] occurrences matches {1..1}
                        }
                    }
                }
            }
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000\"] = < text = <\"Record\"> description = <\"Record\"> >
            [\"at0001\"] = < text = <\"Entry\"> description = <\"Entry\"> >
            [\"at0002\"] = < text = <\"Single\"> description = <\"Single\"> >
            [\"at0003\"] = < text = <\"X\"> description = <\"X\"> >
            [\"at0004\"] = < text = <\"Y\"> description = <\"Y\"> >
        >
    >
";

/// The Web Template of the ADL 2 archetype `source`.
fn adl2(source: &str) -> WebTemplate {
    let source = parse_artefact(source, Dialect::Adl2).unwrap_or_else(|e| panic!("parse: {e:?}"));
    let opt = create_opt(&source, &ArchetypeRepository::default())
        .unwrap_or_else(|e| panic!("the operational template: {e}"));
    build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .unwrap_or_else(|e| panic!("the Web Template: {e}"))
}

/// A record of [`ADL2`] whose `ITEM_SINGLE` holds an element under `id`, or nothing.
fn holding(id: Option<&str>) -> Value {
    let mut single = json!({
        "_type": "ITEM_SINGLE",
        "archetype_node_id": "at0002",
        "name": { "_type": "DV_TEXT", "value": "Single" }
    });
    if let (Some(id), Some(held)) = (id, single.as_object_mut()) {
        let element = json!({
            "_type": "ELEMENT",
            "archetype_node_id": id,
            "name": { "_type": "DV_TEXT", "value": "Z" },
            "value": { "_type": "DV_COUNT", "magnitude": 1 }
        });
        held.insert("item".to_owned(), element);
    }
    json!({
        "_type": "COMPOSITION",
        "archetype_node_id": "openEHR-EHR-COMPOSITION.alternatives.v1",
        "name": { "_type": "DV_TEXT", "value": "Record" },
        "content": [{
            "_type": "EVALUATION",
            "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "Entry" },
            "data": single
        }]
    })
}

/// ADL 2 goes by the same rule (AOM 2 `c_attribute.adoc`, `children`).
#[test]
fn one_of_two_required_alternatives_is_enough_in_adl2() {
    let wt = adl2(ADL2);
    assert_eq!(kinds(&holding(Some("at0003")), &wt), []);
    assert_eq!(kinds(&holding(Some("at0004")), &wt), []);
    assert_eq!(
        kinds(&holding(Some("at0099")), &wt),
        [ValidationKind::Unexpected]
    );
}

/// Whether one has to be there is said by the existence the template states, and by the
/// RM where it states none: `ITEM_SINGLE.item` is mandatory (RM `item_single.adoc`).
#[test]
fn none_of_the_alternatives_is_refused_in_adl2() {
    let none = holding(None);
    let stated = ADL2.replace("item matches {", "item existence matches {1..1} matches {");
    assert_ne!(stated, ADL2);
    assert_eq!(kinds(&none, &adl2(&stated)), [ValidationKind::Required]);
    assert_eq!(kinds(&none, &adl2(ADL2)), []);
    let read = |record: &Value| {
        let single = record.pointer("/content/0/data");
        single.is_some_and(|single| from_canonical_value::<ItemSingle>(single).is_ok())
    };
    assert!(read(&holding(Some("at0003"))));
    assert!(!read(&none), "the RM demands the item");
}
