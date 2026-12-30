// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! A node its template names, beside an open slot that takes the same archetype.
//!
//! The slot stays in the template beside the archetype that fills it (AOM 1.4
//! `c_attribute.adoc`), and `LOCATABLE.name` is a runtime name (RM common
//! `locatable.adoc`), so nothing in a node under another name says which of the
//! two it is.

use openehr_its::opt14;
use openehr_its::opt14::types::{
    ArchetypeSlot, CArchetypeRoot, CAttribute, CMultipleAttribute, CObject,
};
use openehr_rm::v1_2::paths::RmPath;
use openehr_sdt::flat::convert::{
    composition_from_flat, composition_to_flat, composition_to_structured,
};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::navigate::Navigator;
use openehr_sdt::flat::validation::{
    Conformance, conformance, validate_archetype_conformance,
    validate_archetype_conformance_incomplete,
};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::constraint::{
    WebTemplateCodeList, WebTemplateConstraintBinding,
};
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateInput, WebTemplateInputType};
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::{Value, json};

use super::allowed_instances::{REPEATED, baseline, with_named_events};
use super::renamed_nodes::{bounds, count_element, kinds, name_of, naming};

/// The Web Template of the fixture with its `content` constraint changed by `edit`.
pub(super) fn content_changed(edit: impl FnOnce(&mut CMultipleAttribute)) -> WebTemplate {
    let mut opt = opt14::from_xml(REPEATED).unwrap_or_else(|e| panic!("parse: {e}"));
    let content = opt.definition.attributes.iter_mut().find_map(|a| match a {
        CAttribute::CMultipleAttribute(a) if a.rm_attribute_name == "content" => Some(a),
        _ => None,
    });
    edit(content.unwrap_or_else(|| panic!("the fixture constrains content")));
    build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"))
}

/// The one entry of `content`.
pub(super) fn entry_of(content: &mut CMultipleAttribute) -> &mut CArchetypeRoot {
    match content.children.first_mut() {
        Some(CObject::CArchetypeRoot(root)) => root,
        _ => panic!("the fixture constrains an entry"),
    }
}

/// The `events` constraint of `entry`.
pub(super) fn events_of(entry: &mut CArchetypeRoot) -> &mut CMultipleAttribute {
    let history = match entry.attributes.first_mut() {
        Some(CAttribute::CSingleAttribute(data)) => data.children.first_mut(),
        _ => None,
    };
    let events = match history {
        Some(CObject::CComplexObject(history)) => history.attributes.first_mut(),
        _ => None,
    };
    match events {
        Some(CAttribute::CMultipleAttribute(events)) => events,
        _ => panic!("the fixture constrains events"),
    }
}

/// An open slot for any archetype of `rm_type`.
fn open_slot(rm_type: &str) -> CObject {
    CObject::ArchetypeSlot(ArchetypeSlot {
        rm_type_name: rm_type.to_owned(),
        occurrences: bounds(0, None),
        node_id: "at0009".to_owned(),
        includes: Vec::new(),
        excludes: Vec::new(),
    })
}

/// Names the entry of `content` "Seated", `least` to `most` of it, and puts an open
/// slot that takes the same archetype beside it.
pub(super) fn seat(content: &mut CMultipleAttribute, least: i32, most: Option<i32>) {
    let entry = entry_of(content);
    let name = name_of(&baseline(events_of(entry)).attributes);
    entry.attributes.push(naming(name, &["Seated"]));
    entry.occurrences = bounds(least, most);
    content.children.push(open_slot("OBSERVATION"));
}

fn seated_beside_a_slot(least: i32, most: Option<i32>) -> WebTemplate {
    content_changed(|content| seat(content, least, most))
}

/// Puts a copy of the first of `nodes` for each of `names` in their place.
pub(super) fn name_copies(nodes: &mut Value, names: &[&str]) {
    let Value::Array(nodes) = nodes else {
        panic!("the example holds no nodes");
    };
    let node = nodes.first().cloned();
    *nodes = names
        .iter()
        .filter_map(|name| {
            let mut node = node.clone()?;
            *node.pointer_mut("/name/value")? = json!(name);
            Some(node)
        })
        .collect();
    assert_eq!(nodes.len(), names.len(), "each node is named");
}

fn example(wt: &WebTemplate) -> Value {
    example_composition(wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example builds: {e}"))
}

/// An example of `wt` whose entries are named `names`.
pub(super) fn with_named_entries(wt: &WebTemplate, names: &[&str]) -> Value {
    let mut record = with_named_events(wt, &["Follow up"]);
    let content = record.get_mut("content");
    name_copies(
        content.unwrap_or_else(|| panic!("the example holds content")),
        names,
    );
    record
}

/// How many instances of the node at `path` the record holds.
fn held_at(wt: &WebTemplate, record: &Value, path: &str) -> usize {
    let path = path
        .parse::<RmPath>()
        .unwrap_or_else(|e| panic!("{path}: {e}"));
    Navigator::new(wt).instances(record, &path).len()
}

/// How many instances of "Seated" a record of `wt` with the entries `names` holds.
fn seated_among(wt: &WebTemplate, names: &[&str]) -> usize {
    let record = with_named_entries(wt, names);
    let id = archetype_at(&record, "/content/0");
    held_at(wt, &record, &format!("/content[{id},'Seated']"))
}

pub(super) fn archetype_at<'a>(record: &'a Value, node: &str) -> &'a str {
    record
        .pointer(node)
        .and_then(|node| node["archetype_node_id"].as_str())
        .unwrap_or_else(|| panic!("the example holds a node at {node}"))
}

/// The FLAT and the STRUCTURED read of `record` are refused for want of a path.
fn assert_refused(what: &str, record: &Value, wt: &WebTemplate) {
    let flat = composition_to_flat(record, wt);
    assert!(
        matches!(flat, Err(FlatError::ContentWithoutPath { .. })),
        "{what}: {flat:?}"
    );
    let structured = composition_to_structured(record, wt);
    assert!(
        matches!(structured, Err(FlatError::ContentWithoutPath { .. })),
        "{what}: {structured:?}"
    );
}

/// The FLAT and the STRUCTURED read of `record` are answered.
fn assert_read(what: &str, record: &Value, wt: &WebTemplate) {
    let flat = composition_to_flat(record, wt);
    assert!(flat.is_ok(), "{what}: {flat:?}");
    let structured = composition_to_structured(record, wt);
    assert!(structured.is_ok(), "{what}: {structured:?}");
}

/// An open slot stays in the template beside the archetype that fills it (AOM
/// 1.4 `c_attribute.adoc`), so a second one under another name fills the slot.
#[test]
fn a_renamed_second_entry_fills_the_slot_beside_the_named_one() {
    let wt = seated_beside_a_slot(0, Some(1));
    let record = with_named_entries(&wt, &["Seated", "Standing"]);
    assert_eq!(kinds(&record, &wt), []);
}

/// What fills the slot has no FLAT path, and the read says so also where the
/// named entry beside the slot is absent.
#[test]
fn an_entry_in_a_slot_is_not_written_as_the_named_one_beside_it() {
    let wt = seated_beside_a_slot(0, Some(1));
    assert_read(
        "the named entry",
        &with_named_entries(&wt, &["Seated"]),
        &wt,
    );
    for names in [&["Standing"][..], &["Seated", "Standing"]] {
        assert_refused(&names.join(", "), &with_named_entries(&wt, names), &wt);
    }
}

/// An entry in the slot is no instance of the named entry beside it.
#[test]
fn an_entry_in_a_slot_is_no_instance_of_the_named_one_beside_it() {
    let wt = seated_beside_a_slot(0, Some(1));
    assert_eq!(seated_among(&wt, &["Seated"]), 1);
    assert_eq!(seated_among(&wt, &["Seated", "Standing"]), 1);
    assert_eq!(seated_among(&wt, &["Standing"]), 0);
}

/// As many renamed entries as the template demands of the named one (AOM 1.4
/// `master04-constraint_model_package.adoc` §occurrences) are taken for it, and
/// with one more nothing says which of them fills the slot.
#[test]
fn a_renamed_entry_the_template_demands_is_read_beside_a_slot() {
    for (least, most, names, held) in [
        (1, Some(1), &["Standing"][..], 1),
        (1, Some(1), &["Standing", "Lying"], 0),
        (1, None, &["Standing"], 1),
        (1, None, &["Standing", "Lying"], 0),
        (2, None, &["Standing", "Lying"], 2),
        (2, None, &["Standing", "Lying", "Supine"], 0),
    ] {
        let what = format!("{least}..{most:?}, {names:?}");
        let wt = seated_beside_a_slot(least, most);
        assert_eq!(seated_among(&wt, names), held, "{what}");
        let record = with_named_entries(&wt, names);
        if held == 0 {
            assert_refused(&what, &record, &wt);
        } else {
            assert_read(&what, &record, &wt);
        }
    }
}

/// Beside one that has the name, no other one is taken for it, though the template
/// demands two.
#[test]
fn a_renamed_entry_beside_the_named_one_is_not_taken_for_it() {
    let wt = seated_beside_a_slot(2, None);
    let names = ["Seated", "Standing"];
    assert_eq!(seated_among(&wt, &names), 1);
    assert_refused("2..*", &with_named_entries(&wt, &names), &wt);
}

/// A draft may lack the entry its template demands, and the read cannot tell it from
/// a complete version: the one renamed entry is taken for the demanded one in both,
/// and written back it has the name of the template.
#[test]
fn a_lone_renamed_entry_is_taken_for_the_demanded_one_in_a_draft_too() {
    let wt = seated_beside_a_slot(1, Some(1));
    let record = with_named_entries(&wt, &["Standing"]);
    assert_eq!(
        validate_archetype_conformance_incomplete(&record, &wt),
        [],
        "a draft"
    );
    assert_eq!(
        validate_archetype_conformance(&record, &wt),
        [],
        "a complete version"
    );
    let flat = composition_to_flat(&record, &wt).unwrap_or_else(|e| panic!("read: {e}"));
    let built = composition_from_flat(&flat, &wt, "2024-01-01T00:00:00Z")
        .unwrap_or_else(|e| panic!("written back: {e}"));
    assert_eq!(built["content"][0]["name"]["value"], "Seated");
}

/// Nothing tells what fills the slot from an entry the template gives no name, and no
/// name is claimed: each is read under the path of that entry, and written back it
/// has the name of the template.
#[test]
fn an_entry_in_a_slot_beside_one_without_a_name_is_read_as_that_one() {
    let wt = content_changed(|content| content.children.push(open_slot("OBSERVATION")));
    let record = with_named_entries(&wt, &["Standing", "Lying"]);
    assert_eq!(kinds(&record, &wt), []);
    let flat = composition_to_flat(&record, &wt).unwrap_or_else(|e| panic!("read: {e}"));
    let built = composition_from_flat(&flat, &wt, "2024-01-01T00:00:00Z")
        .unwrap_or_else(|e| panic!("written back: {e}"));
    let names = |record: &Value| {
        let entries = record["content"].as_array().into_iter().flatten();
        entries
            .map(|entry| entry["name"]["value"].clone())
            .collect::<Vec<_>>()
    };
    let own = names(&example(&wt)).first().cloned();
    let own = own.unwrap_or_else(|| panic!("the example holds an entry"));
    assert_eq!(names(&built), [own.clone(), own]);
}

const SECTION: &str = "openEHR-EHR-SECTION.adhoc.v1";

/// Puts what `content` holds into a SECTION named "Vital signs", as often as the
/// template allows its named entry, beside an open slot for `slotted` more.
pub(super) fn into_section(content: &mut CMultipleAttribute, slotted: Bounds) {
    let mut section = entry_of(content).clone();
    "SECTION".clone_into(&mut section.rm_type_name);
    SECTION.clone_into(&mut section.archetype_id.value);
    let name = section.attributes.last().cloned();
    let name = name.unwrap_or_else(|| panic!("the entry has a name"));
    let mut items = content.clone();
    "items".clone_into(&mut items.rm_attribute_name);
    section.attributes = vec![
        CAttribute::CMultipleAttribute(items),
        naming(name, &["Vital signs"]),
    ];
    content.children = vec![CObject::CArchetypeRoot(section)];
    push_slots(content, "SECTION", &[slotted]);
}

/// Each container counts for itself: a renamed SECTION the template demands is read
/// with the renamed entry it demands, both beside a slot, and one more in either
/// refuses the read.
#[test]
fn a_slot_within_a_renamed_section_is_judged_on_its_own() {
    let wt = content_changed(|content| {
        seat(content, 1, Some(1));
        into_section(content, (0, None));
    });
    let record = |sections: &[&str], entries: &[&str]| {
        let mut record = example_composition(&wt, DetailLevel::Complete)
            .unwrap_or_else(|e| panic!("the example builds: {e}"));
        name_copies(&mut record["content"][0]["items"], entries);
        name_copies(&mut record["content"], sections);
        record
    };
    for (sections, entries, held) in [
        (&["Vital signs"][..], &["Seated"][..], 1),
        (&["Exam"], &["Seated"], 1),
        (&["Exam"], &["Standing"], 1),
        (&["Exam"], &["Standing", "Lying"], 0),
        (&["Exam"], &["Seated", "Standing"], 1),
        (&["Exam", "Admission"], &["Seated"], 0),
    ] {
        let what = format!("{sections:?}, {entries:?}");
        let record = record(sections, entries);
        let id = archetype_at(&record, "/content/0/items/0");
        let path = format!("/content[{SECTION},'Vital signs']/items[{id},'Seated']");
        assert_eq!(held_at(&wt, &record, &path), held, "{what}");
        if sections.len() == 1 && entries.len() == 1 {
            assert_read(&what, &record, &wt);
        } else {
            assert_refused(&what, &record, &wt);
        }
    }
}

/// The validator checks what stands under a renamed `ITEM_TREE` beside a slot, in an
/// attribute of one value, whichever of the two it is.
#[test]
fn the_content_of_a_renamed_tree_beside_a_slot_is_checked() {
    let wt = content_changed(|content| {
        let entry = entry_of(content);
        let mut tree = entry.clone();
        let events = events_of(entry);
        events.children.truncate(1);
        let event = baseline(events);
        let name = name_of(&event.attributes);
        let Some(CAttribute::CSingleAttribute(data)) = event.attributes.last_mut() else {
            panic!("the fixture constrains the event's data");
        };
        let Some(CObject::CComplexObject(plain)) = data.children.first_mut() else {
            panic!("the fixture constrains a tree");
        };
        let Some(CAttribute::CMultipleAttribute(items)) = plain.attributes.first_mut() else {
            panic!("the fixture constrains the tree's items");
        };
        items.children = vec![CObject::CComplexObject(count_element(
            &name,
            &["X"],
            bounds(0, Some(1)),
        ))];
        tree.rm_type_name.clone_from(&plain.rm_type_name);
        tree.occurrences = plain.occurrences.clone();
        "openEHR-EHR-ITEM_TREE.reading.v1".clone_into(&mut tree.archetype_id.value);
        tree.attributes = plain.attributes.clone();
        tree.attributes.push(naming(name, &["Reading"]));
        data.children = vec![CObject::CArchetypeRoot(tree), open_slot("ITEM_TREE")];
    });
    let record = |name: &str, magnitude: i64| {
        let mut record = with_named_events(&wt, &["Baseline"]);
        let tree = record
            .pointer_mut("/content/0/data/events/0/data")
            .unwrap_or_else(|| panic!("the example's event holds data"));
        assert_eq!(
            tree["archetype_node_id"],
            "openEHR-EHR-ITEM_TREE.reading.v1"
        );
        tree["name"]["value"] = json!(name);
        let value = tree
            .pointer_mut("/items/0/value/magnitude")
            .unwrap_or_else(|| panic!("the example's tree holds a count"));
        *value = json!(magnitude);
        if let Some(entries) = record["content"].as_array_mut() {
            entries.truncate(1);
        }
        record
    };
    let out_of_range = kinds(&record("Reading", 99), &wt);
    assert_eq!(out_of_range.len(), 1, "{out_of_range:?}");
    for name in ["Reading", "Another"] {
        assert_eq!(kinds(&record(name, 5), &wt), [], "{name}");
        assert_eq!(kinds(&record(name, 99), &wt), out_of_range, "{name}");
    }
    assert_read("Reading", &record("Reading", 5), &wt);
    assert_refused("Another", &record("Another", 5), &wt);
}

/// How often the template takes an entry.
pub(super) type Bounds = (i32, Option<i32>);

/// "Seated" `named` times beside open slots, each for as many of its archetype as
/// `slotted` says.
fn seated_beside_slots(named: Bounds, slotted: &[Bounds]) -> WebTemplate {
    content_changed(|content| {
        seat(content, named.0, named.1);
        content.children.pop();
        push_slots(content, "OBSERVATION", slotted);
    })
}

/// Puts an open slot for `rm_type` into `content` for each of `slotted`.
pub(super) fn push_slots(content: &mut CMultipleAttribute, rm_type: &str, slotted: &[Bounds]) {
    for (least, most) in slotted {
        let mut slot = open_slot(rm_type);
        if let CObject::ArchetypeSlot(slot) = &mut slot {
            slot.occurrences = bounds(*least, *most);
        }
        content.children.push(slot);
    }
}

/// The slot takes what the named entry does not (AOM 1.4 `c_attribute.adoc`), each
/// within its own occurrences.
#[test]
fn renamed_entries_are_shared_between_the_named_one_and_the_slot() {
    use ValidationKind::{Occurrences, Required};
    let any = (0, None);
    let one = (1, Some(1));
    let none_or_one = (0, Some(1));
    for (named, slotted, names, expected) in [
        (none_or_one, any, &["Standing", "Lying"][..], &[][..]),
        (one, any, &["Standing", "Lying"], &[]),
        (none_or_one, none_or_one, &["Standing", "Lying"], &[]),
        (
            none_or_one,
            none_or_one,
            &["Standing", "Lying", "Supine"],
            &[Occurrences],
        ),
        (
            none_or_one,
            none_or_one,
            &["Seated", "Standing", "Lying"],
            &[Occurrences],
        ),
        (none_or_one, (1, None), &["Standing"], &[]),
        (one, (1, None), &["Standing"], &[Required]),
        (one, (1, None), &["Seated", "Standing"], &[]),
        (none_or_one, any, &["Seated", "Seated"], &[Occurrences]),
        ((2, None), any, &["Standing"], &[Occurrences]),
    ] {
        let wt = seated_beside_slots(named, &[slotted]);
        let found = kinds(&with_named_entries(&wt, names), &wt);
        assert_eq!(found, expected, "{named:?}, {slotted:?}, {names:?}");
    }
}

/// Each slot beside the named entry takes the archetype, so what one has no room for
/// fills another, and an entry to spare fills the one that has to be filled.
#[test]
fn renamed_entries_are_shared_among_all_slots_that_take_them() {
    use ValidationKind::{Occurrences, Required};
    let any = (0, None);
    let some = (1, None);
    let none_or_one = (0, Some(1));
    let three = ["Seated", "Standing", "Lying"];
    let four = ["Seated", "Standing", "Lying", "Supine"];
    for (slotted, names, expected) in [
        ([none_or_one, any], &three[..], &[][..]),
        ([any, none_or_one], &three, &[]),
        ([none_or_one, none_or_one], &three, &[]),
        ([none_or_one, none_or_one], &four, &[Occurrences]),
        ([any, some], &["Standing"], &[]),
        ([some, some], &["Standing"], &[Required]),
        ([some, some], &["Standing", "Lying"], &[]),
        ([none_or_one, some], &three, &[]),
    ] {
        let wt = seated_beside_slots(none_or_one, &slotted);
        let found = kinds(&with_named_entries(&wt, names), &wt);
        assert_eq!(found, expected, "{slotted:?}, {names:?}");
    }
}

/// An entry the template gives no name takes as many as it allows whatever they are
/// named, and the slot beside it the others.
#[test]
fn entries_are_shared_between_one_without_a_name_and_the_slot() {
    use ValidationKind::{Occurrences, Required};
    let any = (0, None);
    let some = (1, None);
    let one = (1, Some(1));
    let none_or_one = (0, Some(1));
    for (own, slotted, names, expected) in [
        (none_or_one, any, &["Standing", "Lying"][..], &[][..]),
        (one, any, &["Standing", "Standing"], &[]),
        (none_or_one, none_or_one, &["Standing", "Lying"], &[]),
        (
            none_or_one,
            none_or_one,
            &["Standing", "Lying", "Supine"],
            &[Occurrences],
        ),
        (none_or_one, some, &["Standing"], &[]),
        (one, some, &["Standing"], &[Required]),
        (one, some, &["Standing", "Lying"], &[]),
        ((2, None), any, &["Standing"], &[Occurrences]),
    ] {
        let wt = content_changed(|content| {
            entry_of(content).occurrences = bounds(own.0, own.1);
            push_slots(content, "OBSERVATION", &[slotted]);
        });
        let found = kinds(&with_named_entries(&wt, names), &wt);
        assert_eq!(found, expected, "{own:?}, {slotted:?}, {names:?}");
    }
}

/// Each slot is an object with occurrences of its own (AOM 1.4 `c_attribute.adoc`),
/// so its fillers are refused only where no way to put them into the slots holds.
#[test]
fn fillers_go_to_the_slots_that_have_room_for_them() {
    use ValidationKind::{Occurrences, Required};
    let (entry, observation) = ("CARE_ENTRY", "OBSERVATION");
    let any = (0, None);
    let some = (1, None);
    let none_or_one = (0, Some(1));
    let two = &["OBSERVATION", "OBSERVATION"][..];
    let one_of_each = &["OBSERVATION", "EVALUATION"][..];
    for (first, second, fillers, expected) in [
        ((observation, none_or_one), any, two, &[][..]),
        ((observation, any), some, two, &[]),
        ((observation, some), some, &two[..1], &[Required]),
        ((observation, none_or_one), none_or_one, two, &[]),
        ((entry, none_or_one), none_or_one, one_of_each, &[]),
        ((entry, some), some, one_of_each, &[]),
        ((entry, any), some, &one_of_each[1..], &[Required]),
        (
            (entry, none_or_one),
            none_or_one,
            &["OBSERVATION", "OBSERVATION", "EVALUATION"],
            &[Occurrences],
        ),
    ] {
        let wt = content_changed(|content| {
            entry_of(content).occurrences = bounds(0, Some(1));
            push_slots(content, first.0, &[first.1]);
            push_slots(content, observation, &[second]);
        });
        let mut record = with_named_entries(&wt, fillers);
        let entries = record.pointer_mut("/content").and_then(Value::as_array_mut);
        for (entry, rm_type) in entries.into_iter().flatten().zip(fillers) {
            entry["_type"] = json!(rm_type);
            entry["archetype_node_id"] = json!(format!("openEHR-EHR-{rm_type}.filler.v1"));
        }
        let found = kinds(&record, &wt);
        assert_eq!(found, expected, "{first:?}, {second:?}, {fillers:?}");
    }
}

/// A filler that two slots take makes room in the first for one that no other takes,
/// beside an entry the named one leaves to the slots.
#[test]
fn a_filler_makes_room_for_one_that_only_its_slot_takes() {
    let wt = content_changed(|content| {
        seat(content, 1, Some(1));
        content.children.pop();
        push_slots(content, "CARE_ENTRY", &[(0, Some(1))]);
        push_slots(content, "OBSERVATION", &[(1, Some(2))]);
    });
    let mut record = with_named_entries(&wt, &["Seated", "Standing", "Other", "Another"]);
    let entries = record.pointer_mut("/content").and_then(Value::as_array_mut);
    let others = entries.into_iter().flatten().skip(2);
    for (entry, rm_type) in others.zip(["OBSERVATION", "EVALUATION"]) {
        entry["_type"] = json!(rm_type);
        entry["archetype_node_id"] = json!(format!("openEHR-EHR-{rm_type}.filler.v1"));
    }
    assert_eq!(kinds(&record, &wt), []);
}

/// "Seated" `least` to one times with a "Baseline" event, beside an open slot.
fn seated_with_a_baseline(least: i32) -> WebTemplate {
    content_changed(|content| {
        seat(content, least, Some(1));
        let events = events_of(entry_of(content));
        baseline(events).occurrences = bounds(1, Some(1));
    })
}

/// Two renamed entries, each with the event the template demands where `whole` says so.
fn two_renamed(wt: &WebTemplate, whole: [bool; 2]) -> Value {
    let mut record = with_named_entries(wt, &["Standing", "Lying"]);
    let entries = record.pointer_mut("/content").and_then(Value::as_array_mut);
    for (entry, whole) in entries.into_iter().flatten().zip(whole) {
        let event = entry.pointer_mut("/data/events/0/name/value");
        let name = if whole { "Baseline" } else { "Follow up" };
        *event.unwrap_or_else(|| panic!("the entry has an event")) = json!(name);
    }
    record
}

/// Nothing says which of several renamed entries fill the slot, so as many of them
/// as the template demands have to hold to what it says of the named one.
#[test]
fn an_entry_that_may_fill_the_slot_is_not_held_to_the_named_one() {
    for (least, whole, sound) in [
        (0, [false, false], true),
        (1, [true, false], true),
        (1, [false, true], true),
        (1, [false, false], false),
    ] {
        let wt = seated_with_a_baseline(least);
        let found = kinds(&two_renamed(&wt, whole), &wt);
        assert_eq!(found.is_empty(), sound, "{least}, {whole:?}: {found:?}");
    }
}

/// Binds the language of the entry of `wt` to a value set and names another
/// terminology for it.
pub(super) fn bind_language(wt: &mut WebTemplate) {
    let seated = wt.tree.children.iter_mut();
    let mut seated = seated.filter(|node| node.aql_path.starts_with("/content["));
    let seated = seated
        .next()
        .unwrap_or_else(|| panic!("the template has an entry"));
    seated
        .constraint_bindings
        .push(WebTemplateConstraintBinding {
            attr: "language".to_owned(),
            ac_code: "ac0001".to_owned(),
            terminology: "LANGUAGES".to_owned(),
            query_uri: "http://terminology.example/ValueSet/languages".to_owned(),
        });
    seated.code_lists.push(WebTemplateCodeList {
        attr: "language".to_owned(),
        terminology: Some("LANGUAGES".to_owned()),
        codes: Vec::new(),
    });
    // A node without an input has no code list judged.
    seated
        .inputs
        .push(WebTemplateInput::new(WebTemplateInputType::Text, None));
}

/// What two renamed entries of [`seated_with_a_baseline`] raise with a bound language.
fn of_a_bound_language(least: i32, whole: [bool; 2]) -> Conformance {
    let mut wt = seated_with_a_baseline(least);
    let record = two_renamed(&wt, whole);
    bind_language(&mut wt);
    conformance(&record, &wt)
}

/// The one entry that holds to what the template demands of the named one is that
/// one, so its codes are asked and reported as those of the named one.
#[test]
fn the_codes_of_the_entry_the_template_demands_are_asked() {
    for whole in [[true, false], [false, true]] {
        let found = of_a_bound_language(1, whole);
        assert_eq!(found.violations, [], "{whole:?}");
        assert_eq!(found.bound.len(), 1, "{whole:?}: asked");
        assert_eq!(found.unchecked.len(), 1, "{whole:?}: reported");
    }
}

/// Where more entries hold to it than the template demands, nothing says whose codes
/// the value set is for: none is asked, and each is reported.
#[test]
fn a_code_that_may_fill_the_slot_is_reported_and_not_asked() {
    for (least, whole, reported) in [
        (1, [true, true], 2),
        (0, [true, true], 2),
        (0, [true, false], 1),
        (0, [false, false], 0),
    ] {
        let found = of_a_bound_language(least, whole);
        assert_eq!(found.violations, [], "{least}, {whole:?}");
        assert_eq!(found.bound, [], "{least}, {whole:?}: asked");
        assert_eq!(found.unchecked.len(), reported, "{least}, {whole:?}");
        assert_eq!(found.unasked.len(), reported, "{least}, {whole:?}");
    }
}
