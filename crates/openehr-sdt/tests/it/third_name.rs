// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A node under the id of siblings that all have a fixed name, whose own name
//! is none of theirs.
//!
//! An attribute with objects takes no node that conforms to none of them (AOM 1.4
//! `c_attribute.adoc`, `any_allowed`), and the name is a constraint of each.

use openehr_its::opt14;
use openehr_its::opt14::types::{CObject, Intervalofinteger};
use openehr_sdt::flat::validation::{
    validate_archetype_conformance, validate_archetype_conformance_incomplete,
};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::{Value, json};

use super::allowed_instances::with_named_events;
use super::named_beside_slot::{content_changed, seat, with_named_entries};
use super::renamed_nodes::{bounds, elements, found, kinds, name_of, naming, set_elements};

/// At most one.
fn once() -> Intervalofinteger {
    bounds(0, Some(1))
}

/// It is refused, whatever it holds and whatever stands beside it.
#[test]
fn a_node_under_a_third_name_is_refused() {
    let wt = elements(&[(&["X"], once()), (&["Y"], bounds(0, Some(2)))]);
    let refused = [ValidationKind::Unexpected];
    assert_eq!(found(&wt, &[("Z", 1)]), refused, "alone");
    assert_eq!(found(&wt, &[("X", 1), ("Z", 1)]), refused, "beside X");
    assert_eq!(found(&wt, &[("X", 1), ("Y", 1), ("Y", 2)]), []);
}

/// The refusal names the node and the names the template has, and not the one stated,
/// which is content. A draft may lack a node and not hold one the template has no place for.
#[test]
fn the_refusal_names_the_allowed_names_and_holds_for_a_draft() {
    let wt = elements(&[(&["X"], once()), (&["Y"], once())]);
    let mut record = with_named_events(&wt, &["Baseline"]);
    set_elements(&mut record, &[("Invented", 1)]);
    for messages in [
        validate_archetype_conformance(&record, &wt),
        validate_archetype_conformance_incomplete(&record, &wt),
    ] {
        let [message] = &*messages else {
            panic!("one finding: {messages:?}");
        };
        assert!(message.message.contains("'at0004'"), "{message:?}");
        assert!(message.message.ends_with("'X', 'Y'"), "{message:?}");
        assert!(!message.message.contains("Invented"), "{message:?}");
    }
}

/// Without a sibling of its id, or with one under any name, the id alone says what a
/// node is.
#[test]
fn a_name_is_free_where_it_tells_nothing_apart() {
    assert_eq!(found(&elements(&[(&["X"], once())]), &[("Z", 1)]), []);
    let open = elements(&[(&["X"], once()), (&["X", "Y"], bounds(0, Some(2)))]);
    assert_eq!(found(&open, &[("Z", 1)]), []);
}

/// A name that states the archetype's own term is judged by its code: its words may be
/// those of another language.
#[test]
fn a_name_that_states_a_term_is_judged_by_its_code() {
    const TEMPLATE: &str = include_str!("../../../../corpus/templates/ckm/eprescription-fhir.opt");
    const EXAMPLE: &str =
        include_str!("../../../../corpus/templates/ckm/eprescription-fhir.example.json");
    const DATE: &str = "/content/0/activities/0/description/items/8/items/0/items/1";
    let opt = opt14::from_xml(TEMPLATE).unwrap_or_else(|e| panic!("parse: {e}"));
    let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"));
    let read = |words: &str, code: &str, value: &Value| {
        let mut record: Value =
            serde_json::from_str(EXAMPLE).unwrap_or_else(|e| panic!("read: {e}"));
        let date = record.pointer_mut(DATE);
        let date = date.unwrap_or_else(|| panic!("the example holds the date"));
        assert_eq!(date["name"]["value"], "Date discontinued");
        assert_eq!(date["name"]["defining_code"]["code_string"], "at0012");
        date["name"]["value"] = json!(words);
        date["name"]["defining_code"]["code_string"] = json!(code);
        date["value"] = value.clone();
        kinds(&record, &wt)
    };
    let at = json!({ "_type": "DV_DATE_TIME", "value": "2022-02-03T04:05:06Z" });
    let count = json!({ "_type": "DV_COUNT", "magnitude": 1 });
    let own = read("Date discontinued", "at0012", &at);
    assert_eq!(read("Datum gestopt", "at0012", &at), own);
    assert!(read("Datum gestopt", "at0012", &count).len() > own.len());
    let another = read("Datum gestopt", "at0011", &at);
    assert_eq!(another.len(), own.len() + 1, "{another:?}");
}

/// An open slot beside the siblings takes the entry.
#[test]
fn an_entry_a_slot_takes_goes_to_the_slot() {
    let wt = content_changed(|content| {
        seat(content, 0, Some(1));
        let CObject::CArchetypeRoot(mut second) = content.children[0].clone() else {
            panic!("the fixture constrains an entry");
        };
        let name = name_of(&second.attributes);
        second.attributes.retain(|a| *a != name);
        second.attributes.push(naming(name, &["Standing"]));
        content.children.push(CObject::CArchetypeRoot(second));
    });
    let record = with_named_entries(&wt, &["Seated", "Lying"]);
    assert_eq!(kinds(&record, &wt), []);
}
