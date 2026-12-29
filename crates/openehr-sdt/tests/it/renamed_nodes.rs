// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! Which constraint a node of an instance is held to when its name is not the
//! one its template fixes, or when siblings share its node id.
//!
//! `LOCATABLE.archetype_node_id` says which archetype node a data node is and
//! `name` is its runtime name (RM common `locatable.adoc`), so a name tells
//! apart only siblings that share the id (BASE `master11-paths.adoc` §"Using a
//! Name-based Predicate"). Each sibling has its own occurrences (AOM 1.4
//! `master04-constraint_model_package.adoc` §occurrences).

use openehr_its::opt14;
use openehr_its::opt14::types::{
    ArchetypeSlot, CAttribute, CComplexObject, CInteger, CMultipleAttribute, CObject, CPrimitive,
    CPrimitiveObject, CSingleAttribute, Intervalofinteger,
};
use openehr_rm::v1_2::paths::RmPath;
use openehr_sdt::flat::convert::{composition_to_flat, composition_to_structured};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::navigate::Navigator;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::{Value, json};

use super::allowed_instances::{
    REPEATED, assert_rows, baseline, repeated, unnamed_baseline, with_named_events,
};

/// The interval `lower..upper`, `None` for no upper limit.
fn bounds(lower: i32, upper: Option<i32>) -> Intervalofinteger {
    Intervalofinteger {
        lower_included: Some(true),
        upper_included: upper.map(|_| true),
        lower_unbounded: false,
        upper_unbounded: upper.is_none(),
        lower: Some(lower),
        upper,
    }
}

/// The `name` constraint among `attributes`.
fn name_of(attributes: &[CAttribute]) -> CAttribute {
    attributes
        .iter()
        .find(|a| matches!(a, CAttribute::CSingleAttribute(a) if a.rm_attribute_name == "name"))
        .cloned()
        .unwrap_or_else(|| panic!("the fixture fixes a name"))
}

/// `name`, a constraint of the fixture on `LOCATABLE.name`, with `texts` as the
/// texts it allows.
fn naming(mut name: CAttribute, texts: &[&str]) -> CAttribute {
    let list = match &mut name {
        CAttribute::CSingleAttribute(name) => match name.children.first_mut() {
            Some(CObject::CComplexObject(text)) => match text.attributes.first_mut() {
                Some(CAttribute::CSingleAttribute(value)) => match value.children.first_mut() {
                    Some(CObject::CPrimitiveObject(p)) => match p.item.as_deref_mut() {
                        Some(CPrimitive::CString(string)) => Some(&mut string.list),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        },
        CAttribute::CMultipleAttribute(_) => None,
    };
    *list.unwrap_or_else(|| panic!("the fixture fixes a text")) =
        texts.iter().map(|text| (*text).to_owned()).collect();
    name
}

/// Constrains the name of `node` to `texts`, in place of what it had.
fn rename(node: &mut CComplexObject, name: &CAttribute, texts: &[&str]) {
    node.attributes
        .retain(|a| !matches!(a, CAttribute::CSingleAttribute(a) if a.rm_attribute_name == "name"));
    node.attributes.push(naming(name.clone(), texts));
}

/// The `items` constraint of the `ITEM_TREE` under the event `event`.
fn items(event: &mut CComplexObject) -> &mut CMultipleAttribute {
    let tree = event.attributes.iter_mut().find_map(|a| match a {
        CAttribute::CSingleAttribute(a) if a.rm_attribute_name == "data" => a.children.first_mut(),
        _ => None,
    });
    let Some(CObject::CComplexObject(tree)) = tree else {
        panic!("the fixture constrains the event's data");
    };
    match tree.attributes.first_mut() {
        Some(CAttribute::CMultipleAttribute(items)) => items,
        _ => panic!("the fixture constrains the event's items"),
    }
}

/// `ELEMENT[at0004]` under `occurrences`, named one of `texts`, with a
/// `DV_COUNT` of zero to ten.
fn count_element(
    name: &CAttribute,
    texts: &[&str],
    occurrences: Intervalofinteger,
) -> CComplexObject {
    let single = |attribute: &str, child: CObject| {
        CAttribute::CSingleAttribute(CSingleAttribute {
            rm_attribute_name: attribute.to_owned(),
            existence: bounds(0, Some(1)),
            children: vec![child],
        })
    };
    let magnitude = CObject::CPrimitiveObject(CPrimitiveObject {
        rm_type_name: "INTEGER".to_owned(),
        occurrences: bounds(1, Some(1)),
        node_id: String::new(),
        item: Some(Box::new(CPrimitive::CInteger(CInteger {
            list: Vec::new(),
            range: Some(bounds(0, Some(10))),
            assumed_value: None,
        }))),
    });
    let count = CObject::CComplexObject(CComplexObject {
        rm_type_name: "DV_COUNT".to_owned(),
        occurrences: bounds(1, Some(1)),
        node_id: String::new(),
        attributes: vec![single("magnitude", magnitude)],
    });
    CComplexObject {
        rm_type_name: "ELEMENT".to_owned(),
        occurrences,
        node_id: "at0004".to_owned(),
        attributes: vec![naming(name.clone(), texts), single("value", count)],
    }
}

/// A Web Template with one event, whose items are the elements `texts` name,
/// each under its `occurrences`.
fn elements(rows: &[(&[&str], Intervalofinteger)]) -> WebTemplate {
    repeated(|events| {
        events.children.truncate(1);
        let event = baseline(events);
        let name = name_of(&event.attributes);
        items(event).children = rows
            .iter()
            .map(|(texts, occurrences)| {
                CObject::CComplexObject(count_element(&name, texts, occurrences.clone()))
            })
            .collect();
    })
}

/// An `ELEMENT[at0004]` of an instance.
fn element((name, magnitude): (&str, i64)) -> Value {
    json!({
        "_type": "ELEMENT",
        "archetype_node_id": "at0004",
        "name": { "_type": "DV_TEXT", "value": name },
        "value": { "_type": "DV_COUNT", "magnitude": magnitude }
    })
}

/// Leaves the example `record` the first of its entries.
fn keep_one_entry(record: &mut Value) {
    if let Some(entries) = record["content"].as_array_mut() {
        entries.truncate(1);
    }
}

/// Gives each event of `record` the elements `held`, and leaves the example one
/// entry.
fn set_elements(record: &mut Value, held: &[(&str, i64)]) {
    keep_one_entry(record);
    let events = record
        .pointer_mut("/content/0/data/events")
        .and_then(Value::as_array_mut)
        .unwrap_or_else(|| panic!("the example holds events"));
    for event in events {
        let items = event
            .pointer_mut("/data/items")
            .unwrap_or_else(|| panic!("the example's event holds items"));
        *items = held.iter().copied().map(element).collect();
    }
}

/// The kinds of finding `wt` has on an example whose one event holds `held`.
fn found(wt: &WebTemplate, held: &[(&str, i64)]) -> Vec<ValidationKind> {
    let mut record = with_named_events(wt, &["Baseline"]);
    set_elements(&mut record, held);
    kinds(&record, wt)
}

fn kinds(record: &Value, wt: &WebTemplate) -> Vec<ValidationKind> {
    validate_archetype_conformance(record, wt)
        .into_iter()
        .map(|m| m.kind)
        .collect()
}

// ── a renamed node no sibling shares its id with ────────────────────────────

#[test]
fn a_renamed_second_element_is_counted() {
    let wt = elements(&[(&["X"], bounds(0, Some(1)))]);
    assert_eq!(found(&wt, &[("X", 1)]), []);
    assert_eq!(found(&wt, &[("Y", 1)]), []);
    for held in [
        [("X", 1), ("X", 2)],
        [("X", 1), ("Y", 2)],
        [("Y", 1), ("Z", 2)],
    ] {
        assert_eq!(found(&wt, &held), [ValidationKind::Occurrences], "{held:?}");
    }
}

#[test]
fn the_content_of_a_renamed_second_element_is_checked() {
    let wt = elements(&[(&["X"], bounds(0, None))]);
    let out_of_range = found(&wt, &[("X", 99)]);
    assert_eq!(out_of_range.len(), 1, "{out_of_range:?}");
    assert_eq!(found(&wt, &[("X", 1), ("Y", 2)]), []);
    assert_eq!(found(&wt, &[("X", 1), ("Y", 99)]), out_of_range);
}

#[test]
fn siblings_told_apart_by_name_are_counted_each() {
    let wt = elements(&[(&["X"], bounds(0, Some(1))), (&["Y"], bounds(0, Some(2)))]);
    assert_eq!(found(&wt, &[("X", 1), ("Y", 2), ("Y", 3)]), []);
    assert_eq!(
        found(&wt, &[("X", 1), ("X", 2), ("Y", 3)]),
        [ValidationKind::Occurrences]
    );
}

/// One element at two places of an archetype, under two events that fold away:
/// the siblings are those of one container, so the other place says nothing.
#[test]
fn a_renamed_element_is_found_at_each_of_two_places() {
    let two_places = |names: [&str; 2], occurrences: Intervalofinteger| {
        repeated(|events| {
            let mut first = baseline(events).clone();
            let name = name_of(&first.attributes);
            let mut second = first.clone();
            second.node_id = "at0005".to_owned();
            for (event, text) in [&mut first, &mut second].into_iter().zip(names) {
                items(event).children = vec![CObject::CComplexObject(count_element(
                    &name,
                    &[text],
                    occurrences.clone(),
                ))];
            }
            events.children = [first, second].map(CObject::CComplexObject).into();
        })
    };
    let holding = |wt: &WebTemplate, held: &[(&str, i64)]| {
        let mut record = with_named_events(wt, &["Baseline", "Baseline"]);
        record["content"][0]["data"]["events"][1]["archetype_node_id"] = json!("at0005");
        set_elements(&mut record, held);
        kinds(&record, wt)
    };
    for names in [["N", "N"], ["N", "M"]] {
        let mandatory = two_places(names, bounds(1, Some(1)));
        assert_eq!(holding(&mandatory, &[("Z", 1)]), [], "{names:?}");
        assert_eq!(
            holding(&mandatory, &[]),
            [ValidationKind::Required; 2],
            "{names:?}"
        );
        let optional = two_places(names, bounds(0, Some(1)));
        assert_eq!(holding(&optional, &[]), [], "{names:?}");
        assert_eq!(holding(&optional, &[("Z", 1)]), [], "{names:?}");
        assert_eq!(holding(&optional, &[("Z", 99)]).len(), 2, "{names:?}");
        assert_eq!(
            holding(&optional, &[("Y", 1), ("Z", 2)]),
            [ValidationKind::Occurrences; 2],
            "{names:?}"
        );
    }
}

/// [`repeated`] with its entry named "Seated", `least` to `most` of it, beside an
/// open slot that takes the same archetype.
fn seated_beside_a_slot(least: i32, most: Option<i32>) -> WebTemplate {
    let mut opt = opt14::from_xml(REPEATED).unwrap_or_else(|e| panic!("parse: {e}"));
    let content = opt.definition.attributes.iter_mut().find_map(|a| match a {
        CAttribute::CMultipleAttribute(a) if a.rm_attribute_name == "content" => Some(a),
        _ => None,
    });
    let content = content.unwrap_or_else(|| panic!("the fixture constrains content"));
    let Some(CObject::CArchetypeRoot(root)) = content.children.first_mut() else {
        panic!("the fixture constrains an entry");
    };
    let event = match root.attributes.first() {
        Some(CAttribute::CSingleAttribute(data)) => match data.children.first() {
            Some(CObject::CComplexObject(history)) => history.attributes.first(),
            _ => None,
        },
        _ => None,
    };
    let Some(CAttribute::CMultipleAttribute(events)) = event else {
        panic!("the fixture constrains events");
    };
    let name = name_of(&baseline(&mut events.clone()).attributes);
    root.attributes.push(naming(name, &["Seated"]));
    root.occurrences = bounds(least, most);
    content.children.push(CObject::ArchetypeSlot(ArchetypeSlot {
        rm_type_name: "OBSERVATION".to_owned(),
        occurrences: bounds(0, None),
        node_id: "at0009".to_owned(),
        includes: Vec::new(),
        excludes: Vec::new(),
    }));
    build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"))
}

/// An example of `wt` whose entries are named `names`.
fn with_named_entries(wt: &WebTemplate, names: &[&str]) -> Value {
    let mut record = with_named_events(wt, &["Follow up"]);
    let Some(Value::Array(content)) = record.get_mut("content") else {
        panic!("the example holds no content");
    };
    let entry = content.first().cloned();
    *content = names
        .iter()
        .filter_map(|name| {
            let mut entry = entry.clone()?;
            *entry.pointer_mut("/name/value")? = json!(name);
            Some(entry)
        })
        .collect();
    assert_eq!(content.len(), names.len(), "each entry is named");
    record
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
    let read = |names: &[&str]| composition_to_flat(&with_named_entries(&wt, names), &wt);
    assert!(read(&["Seated"]).is_ok(), "the named entry is read");
    for names in [&["Standing"][..], &["Seated", "Standing"]] {
        let flat = read(names);
        assert!(
            matches!(flat, Err(FlatError::ContentWithoutPath { .. })),
            "{names:?}: {flat:?}"
        );
        let structured = composition_to_structured(&with_named_entries(&wt, names), &wt);
        assert!(
            matches!(structured, Err(FlatError::ContentWithoutPath { .. })),
            "{names:?}: {structured:?}"
        );
    }
}

/// How many instances of "Seated" a record of `wt` with the entries `names` holds.
fn seated_among(wt: &WebTemplate, names: &[&str]) -> usize {
    let record = with_named_entries(wt, names);
    let id = record
        .pointer("/content/0/archetype_node_id")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("the example holds an entry"));
    let path = format!("/content[{id},'Seated']");
    let path = path
        .parse::<RmPath>()
        .unwrap_or_else(|e| panic!("{path}: {e}"));
    Navigator::new(wt).instances(&record, &path).len()
}

/// An entry in the slot is no instance of the named entry beside it.
#[test]
fn an_entry_in_a_slot_is_no_instance_of_the_named_one_beside_it() {
    let wt = seated_beside_a_slot(0, Some(1));
    assert_eq!(seated_among(&wt, &["Seated"]), 1);
    assert_eq!(seated_among(&wt, &["Seated", "Standing"]), 1);
    assert_eq!(seated_among(&wt, &["Standing"]), 0);
}

/// A composition holds the entry its template demands (AOM 1.4
/// `master04-constraint_model_package.adoc` §occurrences), so as many renamed
/// ones as it demands are that entry, and with one more nothing says which of them
/// fills the slot.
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
        let flat = composition_to_flat(&record, &wt);
        let structured = composition_to_structured(&record, &wt);
        if held == 0 {
            assert!(
                matches!(flat, Err(FlatError::ContentWithoutPath { .. })),
                "{what}: {flat:?}"
            );
            assert!(
                matches!(structured, Err(FlatError::ContentWithoutPath { .. })),
                "{what}: {structured:?}"
            );
        } else {
            assert!(flat.is_ok(), "{what}: {flat:?}");
            assert!(structured.is_ok(), "{what}: {structured:?}");
        }
    }
}

// ── siblings the Web Template cannot tell apart ─────────────────────────────

/// The Web Template drops a wrapper without content, and what stands under its
/// name is no instance of its sibling for that.
#[test]
fn a_follow_up_without_content_is_not_counted_as_the_baseline() {
    let wt = beside_an_empty_follow_up(|_| ());
    assert_rows(
        "a baseline 0..1 beside follow-ups 0..* of no stated content",
        &wt,
        &[
            (&["Follow up", "Follow up"], &[]),
            (&["Baseline", "Follow up", "Follow up"], &[]),
            (&["Baseline", "Baseline"], &[ValidationKind::Occurrences]),
        ],
    );
}

/// [`repeated`] with a baseline changed by `edit` and a follow-up of no stated
/// content, which the Web Template has no node for.
fn beside_an_empty_follow_up(edit: impl FnOnce(&mut CMultipleAttribute)) -> WebTemplate {
    repeated(|events| {
        let Some(CObject::CComplexObject(follow_up)) = events.children.last_mut() else {
            panic!("the fixture constrains a follow-up");
        };
        items(follow_up).children.clear();
        edit(events);
    })
}

/// The name tells siblings of one node id apart (BASE `master11-paths.adoc`
/// §"Using a Name-based Predicate"), so what stands under the name of a sibling
/// without a node has no FLAT path, and the read is refused.
#[test]
fn a_follow_up_without_a_node_is_not_written_as_its_sibling() {
    let named = beside_an_empty_follow_up(|_| ());
    let unnamed = beside_an_empty_follow_up(unnamed_baseline);
    for (what, wt, first) in [
        ("a named baseline", &named, "Baseline"),
        ("an unnamed event", &unnamed, "At rest"),
    ] {
        let read = |names: &[&str]| composition_to_flat(&with_named_events(wt, names), wt);
        assert!(read(&[first]).is_ok(), "{what} is read");
        for names in [&["Follow up"][..], &[first, "Follow up"]] {
            let flat = read(names);
            assert!(
                matches!(flat, Err(FlatError::ContentWithoutPath { .. })),
                "{what}, {names:?}: {flat:?}"
            );
        }
    }
}

/// The instances of a template node leave out what its sibling's name claims, the
/// sibling having a node or not.
#[test]
fn a_follow_up_without_a_node_is_no_instance_of_its_sibling() {
    let named = beside_an_empty_follow_up(|_| ());
    let unnamed = beside_an_empty_follow_up(unnamed_baseline);
    for (wt, first, predicate) in [
        (&named, "Baseline", "at0002,'Baseline'"),
        (&unnamed, "At rest", "at0002"),
    ] {
        let record = with_named_events(wt, &["Follow up", first]);
        let id = record
            .pointer("/content/0/archetype_node_id")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("the example holds an entry"));
        let count = |names: &[&str]| {
            let path = format!("/content[{id}]/data[at0001]/events[{predicate}]");
            let path = path
                .parse::<RmPath>()
                .unwrap_or_else(|e| panic!("{path}: {e}"));
            let mut record = with_named_events(wt, names);
            keep_one_entry(&mut record);
            Navigator::new(wt).instances(&record, &path).len()
        };
        assert_eq!(count(&[first]), 1, "{predicate}");
        assert_eq!(count(&["Follow up", first]), 1, "{predicate}");
        assert_eq!(count(&["Follow up"]), 0, "{predicate}");
    }
}

#[test]
fn a_cluster_without_content_is_not_counted_as_its_named_sibling() {
    let wt = repeated(|events| {
        events.children.truncate(1);
        let event = baseline(events);
        let name = name_of(&event.attributes);
        let list = items(event);
        let cluster = |text: &str, upper: Option<i32>, children: Vec<CObject>| {
            let mut own = list.clone();
            own.children = children;
            let mut node = CComplexObject {
                rm_type_name: "CLUSTER".to_owned(),
                occurrences: bounds(0, upper),
                node_id: "at0010".to_owned(),
                attributes: vec![CAttribute::CMultipleAttribute(own)],
            };
            rename(&mut node, &name, &[text]);
            CObject::CComplexObject(node)
        };
        let slot = CObject::ArchetypeSlot(ArchetypeSlot {
            rm_type_name: "CLUSTER".to_owned(),
            occurrences: bounds(0, None),
            node_id: "at0011".to_owned(),
            includes: Vec::new(),
            excludes: Vec::new(),
        });
        let children = vec![
            cluster("Left", Some(1), list.children.clone()),
            cluster("Other", None, vec![slot]),
        ];
        list.children = children;
    });
    let holding = |names: &[&str]| {
        let mut record = with_named_events(&wt, &["Baseline"]);
        record["content"][0]["data"]["events"][0]["data"]["items"] = names
            .iter()
            .map(|name| {
                json!({
                    "_type": "CLUSTER",
                    "archetype_node_id": "at0010",
                    "name": { "_type": "DV_TEXT", "value": name },
                    "items": []
                })
            })
            .collect();
        kinds(&record, &wt)
    };
    assert_eq!(holding(&["Left", "Other", "Other"]), []);
    assert_eq!(holding(&["Other", "Other"]), []);
    assert_eq!(holding(&["Left", "Left"]), [ValidationKind::Occurrences]);
}

/// A name fixed to one of several texts is in no path, so both constraints have
/// one, and what stands there is held to what the two allow together.
#[test]
fn events_of_one_path_are_counted_together() {
    let with = |least: i32, most: Option<i32>| {
        repeated(|events| {
            let name = name_of(&baseline(events).attributes);
            let single = baseline(events);
            single.occurrences = bounds(least, Some(1));
            rename(single, &name, &["Lying", "Seated"]);
            let Some(CObject::CComplexObject(repeating)) = events.children.last_mut() else {
                panic!("the fixture constrains a second event");
            };
            repeating.occurrences = bounds(0, most);
            rename(repeating, &name, &["Standing", "Walking"]);
        })
    };
    assert_rows(
        "a position at rest 0..1 beside others 0..*",
        &with(0, None),
        &[
            (&["Lying"], &[]),
            (&["Standing", "Walking"], &[]),
            (&["Seated", "Standing", "Walking"], &[]),
        ],
    );
    assert_rows(
        "a position at rest 1..1 beside others 0..2",
        &with(1, Some(2)),
        &[
            (&["Seated", "Standing", "Walking"], &[]),
            (
                &[],
                &[ValidationKind::Required, ValidationKind::Cardinality],
            ),
            (
                &["Seated", "Standing", "Walking", "Walking"],
                &[ValidationKind::Occurrences],
            ),
        ],
    );
}

#[test]
fn elements_of_one_path_are_counted_together() {
    let wt = elements(&[
        (&["A", "B"], bounds(0, Some(1))),
        (&["C", "D"], bounds(0, Some(1))),
    ]);
    assert_eq!(found(&wt, &[("A", 1), ("C", 2)]), []);
    assert_eq!(
        found(&wt, &[("A", 1), ("C", 2), ("D", 3)]),
        [ValidationKind::Occurrences]
    );
}

/// Each object is asked for under its own occurrences (AOM 1.4 `master04`
/// §occurrences), so one instance does not stand for two mandatory ones.
#[test]
fn two_mandatory_elements_of_one_path_are_both_asked_for() {
    let wt = elements(&[
        (&["A", "B"], bounds(1, Some(1))),
        (&["C", "D"], bounds(1, Some(1))),
    ]);
    assert_eq!(found(&wt, &[("A", 1), ("C", 2)]), []);
    assert_eq!(found(&wt, &[("A", 1)]), [ValidationKind::Occurrences]);
    assert_eq!(found(&wt, &[]), [ValidationKind::Required]);
}

/// Two events of one path that both fold away, the first with `first` and the
/// second with `second` mandatory elements of one path, each event of the record
/// holding `held`.
fn found_in_twins(first: usize, second: usize, held: &[(&str, i64)]) -> Vec<ValidationKind> {
    let wt = repeated(|events| {
        let mut twins = [baseline(events).clone(), baseline(events).clone()];
        let name = name_of(&twins[0].attributes);
        let texts: [&[&str]; 2] = [&["Lying", "Seated"], &["Standing", "Walking"]];
        for ((event, own), count) in twins.iter_mut().zip(texts).zip([first, second]) {
            rename(event, &name, own);
            items(event).children = [["A", "B"], ["C", "D"]]
                .iter()
                .take(count)
                .map(|texts| {
                    CObject::CComplexObject(count_element(&name, texts, bounds(1, Some(1))))
                })
                .collect();
        }
        events.children = twins.map(CObject::CComplexObject).into();
    });
    let mut record = with_named_events(&wt, &["Seated", "Walking"]);
    set_elements(&mut record, held);
    kinds(&record, &wt)
}

/// The occurrences of an object are those in one container, so what one event may
/// hold says nothing of the other.
#[test]
fn elements_of_one_path_are_counted_in_each_of_two_events_of_one_path() {
    assert_eq!(found_in_twins(2, 2, &[("A", 1), ("C", 2)]), []);
    assert_eq!(
        found_in_twins(2, 2, &[("A", 1)]),
        [ValidationKind::Occurrences; 2]
    );
    assert_eq!(
        found_in_twins(2, 2, &[("A", 1), ("C", 2), ("D", 3)]),
        [ValidationKind::Occurrences; 2]
    );
}

/// No path tells the two events apart, so each is held to the looser of the two.
#[test]
fn an_event_is_held_to_no_more_than_its_twin_of_one_path_allows() {
    for (first, second) in [(2, 1), (1, 2)] {
        assert_eq!(found_in_twins(first, second, &[("A", 1)]), []);
        assert_eq!(found_in_twins(first, second, &[("A", 1), ("C", 2)]), []);
        assert_eq!(
            found_in_twins(first, second, &[("A", 1), ("C", 2), ("D", 3)]),
            [ValidationKind::Occurrences; 2]
        );
    }
}
