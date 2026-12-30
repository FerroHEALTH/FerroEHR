// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! The entries the open slots beside a named one have no room for.
//!
//! The slot stays in the template beside the archetype that fills it (AOM 1.4
//! `c_attribute.adoc`), and each object keeps its own occurrences (AOM 1.4
//! `master04-constraint_model_package.adoc` §occurrences). What no slot has room for
//! is the named entry whatever it is called, and has to hold to its rules.

use openehr_its::opt14::types::{CAttribute, CObject};
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::validation::{
    conformance, validate_archetype_conformance, validate_archetype_conformance_incomplete,
};
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::{Value, json};

use super::allowed_instances::baseline;
use super::named_beside_slot::{
    Bounds, bind_language, content_changed, entry_of, events_of, into_section, name_copies,
    push_slots, seat, with_named_entries,
};
use super::renamed_nodes::bounds;

const ANY: Bounds = (0, None);
const UP_TO_ONE: Bounds = (0, Some(1));
const UP_TO_TWO: Bounds = (0, Some(2));

/// "Seated" `named` times with at most one "Baseline" event, beside open slots for as
/// many as `slotted` says.
fn seated(named: Bounds, slotted: &[Bounds]) -> WebTemplate {
    content_changed(|content| {
        seat(content, named.0, named.1);
        content.children.pop();
        push_slots(content, "OBSERVATION", slotted);
        baseline(events_of(entry_of(content))).occurrences = bounds(0, Some(1));
    })
}

/// Entries named `names`, each with one "Baseline" event where `sound` says so, and
/// with one more than the template allows where not.
fn entries(wt: &WebTemplate, names: &[&str], sound: &[bool]) -> Value {
    let mut record = with_named_entries(wt, names);
    let content = record.pointer_mut("/content");
    set_events(
        content.unwrap_or_else(|| panic!("the example holds content")),
        sound,
    );
    record
}

/// Gives each of `entries` one "Baseline" event, and one more where `sound` says no.
fn set_events(entries: &mut Value, sound: &[bool]) {
    for (entry, sound) in entries.as_array_mut().into_iter().flatten().zip(sound) {
        let events = entry.pointer_mut("/data/events");
        let held: &[&str] = if *sound {
            &["Baseline"]
        } else {
            &["Baseline", "Baseline"]
        };
        name_copies(
            events.unwrap_or_else(|| panic!("the entry has events")),
            held,
        );
    }
}

/// Whether `record` is accepted, complete and as a draft alike.
fn accepted(record: &Value, wt: &WebTemplate) -> bool {
    let whole = validate_archetype_conformance(record, wt);
    let draft = validate_archetype_conformance_incomplete(record, wt);
    assert_eq!(whole.is_empty(), draft.is_empty(), "{whole:?}, {draft:?}");
    whole.is_empty()
}

const RENAMED: [&str; 3] = ["Standing", "Lying", "Supine"];

/// As many renamed entries as no slot has room for have to hold to the named one.
#[test]
fn what_no_slot_has_room_for_is_held_to_the_named_one() {
    for (named, slotted, sound, expected) in [
        (UP_TO_ONE, &[UP_TO_ONE][..], &[false, false][..], false),
        (UP_TO_ONE, &[UP_TO_ONE], &[true, false], true),
        (UP_TO_ONE, &[UP_TO_ONE], &[false, true], true),
        (UP_TO_ONE, &[UP_TO_ONE], &[true, true], true),
        (UP_TO_ONE, &[UP_TO_TWO], &[false, false], true),
        (UP_TO_ONE, &[ANY], &[false, false], true),
        (UP_TO_ONE, &[UP_TO_ONE, UP_TO_ONE], &[false; 3], false),
        (UP_TO_ONE, &[UP_TO_ONE, UP_TO_ONE], &[false, false], true),
        (
            UP_TO_ONE,
            &[UP_TO_ONE, UP_TO_ONE],
            &[false, false, true],
            true,
        ),
        (UP_TO_TWO, &[UP_TO_ONE], &[true, false, false], false),
        (UP_TO_TWO, &[UP_TO_ONE], &[true, false, true], true),
    ] {
        let wt = seated(named, slotted);
        let names = RENAMED.get(..sound.len());
        let names = names.unwrap_or_else(|| panic!("a name for each entry"));
        let record = entries(&wt, names, sound);
        assert_eq!(
            accepted(&record, &wt),
            expected,
            "{named:?}, {slotted:?}, {sound:?}"
        );
    }
}

/// So is an entry the template gives no name, whatever they are called.
#[test]
fn what_no_slot_has_room_for_is_held_to_the_entry_without_a_name() {
    for (own, slotted, sound, expected) in [
        (UP_TO_ONE, &[UP_TO_ONE][..], &[false, false][..], false),
        (UP_TO_ONE, &[UP_TO_ONE], &[false, true], true),
        (UP_TO_ONE, &[ANY], &[false, false], true),
        (UP_TO_ONE, &[UP_TO_ONE, UP_TO_ONE], &[false; 3], false),
        (UP_TO_TWO, &[UP_TO_ONE], &[true, false, false], false),
        (UP_TO_TWO, &[UP_TO_ONE], &[true, false, true], true),
    ] {
        let wt = content_changed(|content| {
            let entry = entry_of(content);
            entry.occurrences = bounds(own.0, own.1);
            baseline(events_of(entry)).occurrences = bounds(0, Some(1));
            push_slots(content, "OBSERVATION", slotted);
        });
        let names = RENAMED.get(..sound.len());
        let names = names.unwrap_or_else(|| panic!("a name for each entry"));
        let record = entries(&wt, names, sound);
        assert_eq!(
            accepted(&record, &wt),
            expected,
            "{own:?}, {slotted:?}, {sound:?}"
        );
    }
}

/// Beside one under its own name too: where the template allows more of it than carry
/// the name, the slots may leave it a renamed one.
#[test]
fn what_no_slot_has_room_for_is_held_to_the_named_one_beside_another() {
    let names = ["Seated", "Standing", "Lying"];
    for (named, slot, sound, expected) in [
        (UP_TO_TWO, UP_TO_ONE, [true, false, false], false),
        (UP_TO_TWO, UP_TO_ONE, [true, true, false], true),
        (UP_TO_TWO, UP_TO_ONE, [true, false, true], true),
        (UP_TO_TWO, UP_TO_TWO, [true, false, false], true),
        (ANY, UP_TO_ONE, [true, false, false], false),
        (ANY, UP_TO_ONE, [true, true, false], true),
        (UP_TO_ONE, UP_TO_TWO, [true, false, false], true),
        (UP_TO_ONE, ANY, [false, true, true], false),
    ] {
        let wt = seated(named, &[slot]);
        let record = entries(&wt, &names, &sound);
        assert_eq!(
            accepted(&record, &wt),
            expected,
            "{named:?}, {slot:?}, {sound:?}"
        );
    }
}

/// Two archetypes share the room of one slot.
#[test]
fn two_archetypes_share_the_room_of_a_slot() {
    const OTHER: &str = "openEHR-EHR-OBSERVATION.other.v1";
    for (slot, sound, expected) in [
        ((0, Some(3)), [false; 4], false),
        ((0, Some(4)), [false; 4], true),
        ((0, Some(3)), [false, true, false, false], true),
        ((0, Some(3)), [false, false, true, false], true),
        ((0, Some(2)), [false, true, false, false], false),
        ((0, Some(2)), [false, true, true, false], true),
    ] {
        let wt = content_changed(|content| {
            seat(content, 0, Some(1));
            content.children.pop();
            let entry = entry_of(content);
            baseline(events_of(entry)).occurrences = bounds(0, Some(1));
            let mut other = entry.clone();
            OTHER.clone_into(&mut other.archetype_id.value);
            content.children.push(CObject::CArchetypeRoot(other));
            push_slots(content, "OBSERVATION", &[slot]);
        });
        let mut record = entries(&wt, &["Standing", "Lying", "Supine", "Prone"], &sound);
        let content = record.pointer_mut("/content").and_then(Value::as_array_mut);
        for entry in content.into_iter().flatten().skip(2) {
            entry["archetype_node_id"] = json!(OTHER);
        }
        assert_eq!(accepted(&record, &wt), expected, "{slot:?}, {sound:?}");
    }
}

/// A renamed SECTION in which the slot has no room for an entry does not hold to the
/// named one, so it can only fill the slot beside that.
#[test]
fn a_section_is_held_to_what_its_own_slot_has_no_room_for() {
    let wt = content_changed(|content| {
        seat(content, 0, Some(1));
        into_section(content, UP_TO_ONE);
        let section = entry_of(content);
        let items = section.attributes.first_mut();
        let Some(CAttribute::CMultipleAttribute(items)) = items else {
            panic!("the section has items");
        };
        items.children.pop();
        push_slots(items, "OBSERVATION", &[UP_TO_ONE]);
        baseline(events_of(entry_of(items))).occurrences = bounds(0, Some(1));
    });
    for (sections, expected) in [
        (&[[true, false]][..], true),
        (&[[false, false]], false),
        (&[[true, false], [false, true]], true),
        (&[[false, false], [true, false]], true),
        (&[[true, false], [false, false]], true),
        (&[[false, false], [false, false]], false),
    ] {
        let names = ["Exam", "Admission"];
        let names = names.get(..sections.len());
        let names = names.unwrap_or_else(|| panic!("a name for each section"));
        let mut record = example_composition(&wt, DetailLevel::Complete)
            .unwrap_or_else(|e| panic!("the example builds: {e}"));
        name_copies(&mut record["content"], names);
        let held = record["content"].as_array_mut().into_iter().flatten();
        for (section, sound) in held.zip(sections) {
            name_copies(&mut section["items"], &["Standing", "Lying"]);
            set_events(&mut section["items"], sound);
        }
        assert_eq!(accepted(&record, &wt), expected, "{sections:?}");
    }
}

/// The codes of exactly as many as no slot has room for are asked; with more sound ones
/// nothing says whose they are, and each is reported.
#[test]
fn the_codes_of_what_no_slot_has_room_for_are_asked() {
    for (named, names, sound, asked, reported) in [
        (UP_TO_ONE, &RENAMED[..2], &[true, false][..], 1, 0),
        (UP_TO_ONE, &RENAMED[..2], &[false, true], 1, 0),
        (UP_TO_ONE, &RENAMED[..2], &[true, true], 0, 2),
        (UP_TO_TWO, &RENAMED[..], &[true, false, true], 2, 0),
        (UP_TO_TWO, &RENAMED[..], &[true, true, true], 0, 3),
        (
            UP_TO_TWO,
            &["Seated", "Standing", "Lying"],
            &[true, true, false],
            2,
            0,
        ),
        (
            UP_TO_TWO,
            &["Seated", "Standing", "Lying"],
            &[true, true, true],
            1,
            2,
        ),
    ] {
        let mut wt = seated(named, &[UP_TO_ONE]);
        let record = entries(&wt, names, sound);
        bind_language(&mut wt);
        let found = conformance(&record, &wt);
        assert_eq!(found.violations, [], "{named:?}, {names:?}, {sound:?}");
        assert_eq!(
            (found.bound.len(), found.unasked.len()),
            (asked, reported),
            "{named:?}, {names:?}, {sound:?}"
        );
    }
}
