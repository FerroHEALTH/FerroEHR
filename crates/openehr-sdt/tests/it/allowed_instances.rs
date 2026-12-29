// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! An instance its template allows is accepted: the other direction of
//! [`super::mandatory_nodes`].
//!
//! The bounds are read from the operational template itself (AOM 1.4
//! `master04-constraint_model_package.adoc` §existence, §cardinality,
//! §occurrences).

use std::collections::BTreeSet;

use openehr_its::opt14;
use openehr_its::opt14::types::{
    CAttribute, CComplexObject, CMultipleAttribute, CObject, CPrimitive, Intervalofinteger,
    OperationalTemplate,
};
use openehr_sdt::flat::convert::{composition_from_flat, composition_to_flat};
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::Value;

use super::mandatory_nodes::{carries, vendored};

// ── a folded event beside an event of the same node id ──────────────────────

/// `POINT_EVENT[at0002,'Baseline']` `0..1`, which the Web Template folds away,
/// beside `POINT_EVENT[at0002,'Follow up']` `0..*`, which stays a node of it.
const REPEATED: &str = include_str!("../fixtures/repeated_event_name/repeated_event_name.opt");

/// The `events` constraint under `attributes`.
fn events_constraint(attributes: &mut [CAttribute]) -> Option<&mut CMultipleAttribute> {
    attributes.iter_mut().find_map(|attribute| {
        let children = match attribute {
            CAttribute::CMultipleAttribute(a) => {
                if a.rm_attribute_name == "events" {
                    return Some(a);
                }
                &mut a.children
            }
            CAttribute::CSingleAttribute(a) => &mut a.children,
        };
        children.iter_mut().find_map(|child| match child {
            CObject::CArchetypeRoot(root) => events_constraint(&mut root.attributes),
            CObject::CComplexObject(node) => events_constraint(&mut node.attributes),
            _ => None,
        })
    })
}

/// The Web Template of [`REPEATED`], its `events` constraint changed by `edit`.
fn repeated(edit: impl FnOnce(&mut CMultipleAttribute)) -> WebTemplate {
    let mut opt = opt14::from_xml(REPEATED).unwrap_or_else(|e| panic!("parse: {e}"));
    edit(
        events_constraint(&mut opt.definition.attributes)
            .unwrap_or_else(|| panic!("the fixture constrains events")),
    );
    build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"))
}

/// The baseline of `events`, the first of its two.
fn baseline(events: &mut CMultipleAttribute) -> &mut CComplexObject {
    match events.children.first_mut() {
        Some(CObject::CComplexObject(node)) => node,
        _ => panic!("the fixture constrains a baseline"),
    }
}

/// The baseline of `events` with its name left open.
fn unnamed_baseline(events: &mut CMultipleAttribute) {
    baseline(events).attributes.retain(
        |a| !matches!(a, CAttribute::CSingleAttribute(name) if name.rm_attribute_name == "name"),
    );
}

/// An example of `wt` whose events carry `names`, all under `at0002`.
fn with_named_events(wt: &WebTemplate, names: &[&str]) -> Value {
    let mut record = example_composition(wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example builds: {e}"));
    let events = record
        .pointer_mut("/content/0/data/events")
        .and_then(Value::as_array_mut)
        .unwrap_or_else(|| panic!("the example holds events"));
    let event = events
        .first()
        .cloned()
        .unwrap_or_else(|| panic!("the example holds an event"));
    assert!(carries(&event, "at0002"), "{event}");
    *events = names
        .iter()
        .map(|name| {
            let mut own = event.clone();
            if let Some(value) = own.pointer_mut("/name/value") {
                *value = Value::from(*name);
            }
            own
        })
        .collect();
    record
}

/// The kinds of finding `wt` has on an example whose events carry `names`.
fn kinds(wt: &WebTemplate, names: &[&str]) -> Vec<ValidationKind> {
    validate_archetype_conformance(&with_named_events(wt, names), wt)
        .into_iter()
        .map(|m| m.kind)
        .collect()
}

/// Asserts what `wt` finds on each row's events.
fn assert_rows(what: &str, wt: &WebTemplate, rows: &[(&[&str], &[ValidationKind])]) {
    let wrong: Vec<String> = rows
        .iter()
        .map(|(names, expected)| (names, expected, kinds(wt, names)))
        .filter(|(_, expected, found)| found != *expected)
        .map(|(names, expected, found)| {
            format!("{names:?}: expected {expected:?}, found {found:?}")
        })
        .collect();
    assert!(wrong.is_empty(), "{what}:\n{}", wrong.join("\n"));
}

/// The name tells siblings of one node id apart (BASE `master11-paths.adoc`
/// §"Using a Name-based Predicate"), so a follow-up is no baseline.
#[test]
fn a_follow_up_is_not_counted_as_the_named_baseline() {
    let wt = repeated(|_| ());
    assert_rows(
        "a baseline 0..1 beside follow-ups 0..*",
        &wt,
        &[
            (&["Follow up"], &[]),
            (&["Follow up", "Follow up"], &[]),
            (&["Baseline"], &[]),
            (&["Baseline", "Follow up", "Follow up"], &[]),
            (&["Baseline", "Baseline"], &[ValidationKind::Occurrences]),
        ],
    );
}

/// An event whose template leaves the name open takes what no sibling names.
#[test]
fn a_follow_up_is_not_counted_as_the_unnamed_event() {
    let wt = repeated(unnamed_baseline);
    assert_rows(
        "an unnamed event 0..1 beside follow-ups 0..*",
        &wt,
        &[
            (&["Follow up", "Follow up"], &[]),
            (&["At rest", "Follow up", "Follow up"], &[]),
            (&["At rest", "Standing"], &[ValidationKind::Occurrences]),
        ],
    );
}

#[test]
fn a_follow_up_does_not_stand_for_the_mandatory_baseline() {
    let wt = repeated(|events| baseline(events).occurrences.lower = Some(1));
    assert_rows(
        "a baseline 1..1 beside follow-ups 0..*",
        &wt,
        &[
            (&["Follow up"], &[ValidationKind::Required]),
            (&["Follow up", "Follow up"], &[ValidationKind::Required]),
            (&["Baseline"], &[]),
            (&["Baseline", "Follow up"], &[]),
        ],
    );
}

/// Two constraints of one path each allow their own (AOM 1.4 `master04`
/// §occurrences bounds one object node).
#[test]
fn two_events_of_one_path_are_each_allowed() {
    let wt = repeated(|events| {
        let twin = CObject::CComplexObject(baseline(events).clone());
        events.children = vec![twin.clone(), twin];
    });
    assert_rows(
        "two baselines 0..1",
        &wt,
        &[
            (&["Baseline"], &[]),
            (&["Baseline", "Baseline"], &[]),
            (
                &["Baseline", "Baseline", "Baseline"],
                &[ValidationKind::Occurrences],
            ),
        ],
    );
}

/// `LOCATABLE.name` is the runtime name of a node and `archetype_node_id` says
/// which archetype node it is (RM common `locatable.adoc`), so an event keeps
/// its bounds under another name when no sibling shares its id.
#[test]
fn a_renamed_single_event_is_still_that_event() {
    let wt = repeated(|events| events.children.truncate(1));
    assert_rows(
        "a baseline 0..1 alone",
        &wt,
        &[
            (&["Baseline"], &[]),
            (&["At rest"], &[]),
            (&["Baseline", "At rest"], &[ValidationKind::Occurrences]),
            (&["At rest", "Standing"], &[ValidationKind::Occurrences]),
        ],
    );
}

/// FLAT names each event by its own path, so both kinds pass through it.
#[test]
fn a_baseline_and_its_follow_ups_pass_through_flat() {
    let wt = repeated(|_| ());
    for names in [
        &["Follow up", "Follow up"][..],
        &["Baseline", "Follow up"],
        &["Baseline", "Follow up", "Follow up"],
    ] {
        let record = with_named_events(&wt, names);
        let flat = composition_to_flat(&record, &wt).unwrap_or_else(|e| panic!("{names:?}: {e}"));
        let built = composition_from_flat(&flat, &wt, "2024-01-01T00:00:00Z")
            .unwrap_or_else(|e| panic!("{names:?}: {e}"));
        let mut read: Vec<&str> = built
            .pointer("/content/0/data/events")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|event| event.pointer("/name/value").and_then(Value::as_str))
            .collect();
        read.sort_unstable();
        assert_eq!(read, names, "{flat:?}");
        assert_eq!(validate_archetype_conformance(&built, &wt), [], "{names:?}");
    }
}

/// A summary with the Apgar score of a newborn, whose events at one, five and ten
/// minutes are each `0..1`, fix their `EVENT.offset` and fold away.
const PERINATAL: &str = include_str!("../fixtures/better/MED - Perinatal history Summary.opt");

/// The first node under `value` with the archetype node id `id`.
fn node_mut<'a>(value: &'a mut Value, id: &str) -> Option<&'a mut Value> {
    if carries(value, id) {
        return Some(value);
    }
    match value {
        Value::Array(members) => members.iter_mut().find_map(|m| node_mut(m, id)),
        Value::Object(members) => members.values_mut().find_map(|m| node_mut(m, id)),
        _ => None,
    }
}

/// Every attribute of an event is asked of an event that is there (AOM 1.4
/// `master04` §existence), so a score taken once owes no later one.
#[test]
fn an_apgar_score_at_one_minute_owes_none_of_the_later_ones() {
    let opt = opt14::from_xml(PERINATAL).unwrap_or_else(|e| panic!("parse: {e}"));
    let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"));
    let mut record = example_composition(&wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example builds: {e}"));
    assert_eq!(validate_archetype_conformance(&record, &wt), []);
    let events = node_mut(&mut record, "openEHR-EHR-OBSERVATION.apgar.v1")
        .and_then(|score| score.pointer_mut("/data/events"))
        .and_then(Value::as_array_mut)
        .unwrap_or_else(|| panic!("the example holds an Apgar score"));
    assert!(events.len() > 1, "{} events", events.len());
    events.retain(|event| carries(event, "at0003"));
    assert_eq!(events.len(), 1, "the score at one minute");
    assert_eq!(validate_archetype_conformance(&record, &wt), []);
}

// ── a container that is not there ───────────────────────────────────────────

/// Existence says "whether the whole container [...] is mandatory or not" (ADL
/// 1.4 `master05-cadl.adoc` §Existence), so one that may be absent and is asks
/// for none of its children.
#[test]
fn a_mandatory_event_is_not_asked_of_an_absent_optional_container() {
    let without_events = |least: i32| {
        let wt = repeated(|events| {
            events.existence.lower = Some(least);
            baseline(events).occurrences.lower = Some(1);
        });
        let mut record = with_named_events(&wt, &["Baseline"]);
        record
            .pointer_mut("/content/0/data")
            .and_then(Value::as_object_mut)
            .and_then(|history| history.remove("events"))
            .unwrap_or_else(|| panic!("the example holds events"));
        validate_archetype_conformance(&record, &wt)
            .into_iter()
            .map(|m| (m.kind, m.path.ends_with("/events")))
            .collect::<Vec<_>>()
    };
    assert_eq!(without_events(0), [], "existence 0..1");
    assert_eq!(
        without_events(1),
        [(ValidationKind::Required, true)],
        "existence 1..1 is asked at the container"
    );
}

// ── every vendored OPT 1.4, varied within what it allows ────────────────────

/// What the case reads of one object constraint.
struct Object<'a> {
    rm_type: &'a str,
    id: &'a str,
    name: Option<&'a str>,
    attributes: &'a [CAttribute],
    occurrences: &'a Intervalofinteger,
}

/// `constraint` as an [`Object`]; `None` for one no instance node stands for.
fn object(constraint: &CObject) -> Option<Object<'_>> {
    match constraint {
        CObject::CArchetypeRoot(root) => Some(Object {
            rm_type: &root.rm_type_name,
            id: &root.archetype_id.value,
            name: fixed_name(&root.attributes),
            attributes: &root.attributes,
            occurrences: &root.occurrences,
        }),
        CObject::CComplexObject(node) => Some(Object {
            rm_type: &node.rm_type_name,
            id: &node.node_id,
            name: fixed_name(&node.attributes),
            attributes: &node.attributes,
            occurrences: &node.occurrences,
        }),
        _ => None,
    }
}

/// The constraints `attributes` put on the single-valued attribute `wanted`.
fn single<'a>(attributes: &'a [CAttribute], wanted: &str) -> &'a [CObject] {
    attributes
        .iter()
        .find_map(|a| match a {
            CAttribute::CSingleAttribute(a) if a.rm_attribute_name == wanted => {
                Some(a.children.as_slice())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// The one text `attributes` fix `name/value` to.
fn fixed_name(attributes: &[CAttribute]) -> Option<&str> {
    single(attributes, "name")
        .iter()
        .filter_map(object)
        .flat_map(|name| single(name.attributes, "value"))
        .find_map(|value| match value {
            CObject::CPrimitiveObject(p) => match p.item.as_deref() {
                Some(CPrimitive::CString(text)) => match text.list.as_slice() {
                    [only] => Some(only.as_str()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
}

/// Whether `instance` is a node of the sibling `index` of `siblings`: by its id,
/// and by its name where siblings share the id. `None` where the names do not
/// tell them apart.
fn stands_for(siblings: &[CObject], index: usize) -> Option<impl Fn(&Value) -> bool> {
    let own = object(siblings.get(index)?).filter(|own| !own.id.is_empty())?;
    let others: Vec<Option<&str>> = siblings
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != index)
        .filter_map(|(_, sibling)| object(sibling))
        .filter(|other| other.id == own.id)
        .map(|other| other.name)
        .collect();
    let told_apart = !others.contains(&own.name);
    told_apart.then_some(move |instance: &Value| {
        let name = instance.pointer("/name/value").and_then(Value::as_str);
        carries(instance, own.id)
            && (others.is_empty()
                || match own.name {
                    Some(fixed) => name == Some(fixed),
                    None => !others.contains(&name),
                })
    })
}

/// Whether the Web Template folds the sibling `index` of `siblings` away as a
/// single event (master04 §"Conditionally Collapsed Wrapper Types").
fn is_single_event(siblings: &[CObject], own: &Object<'_>) -> bool {
    let event = |rm_type: &str| rm_type.ends_with("EVENT");
    event(own.rm_type)
        && own.occurrences.upper == Some(1)
        && siblings
            .iter()
            .filter_map(object)
            .all(|other| !event(other.rm_type) || other.rm_type == own.rm_type)
}

/// One change of a container the template allows: it takes the object that holds
/// the container, the container's constraint and its path, and adds the path of
/// what it changed.
type Change = fn(&mut Value, &CMultipleAttribute, &str, &mut BTreeSet<String>);

/// Applies `change` to every container `depth` containers below `instance`, an
/// object of `attributes` at `path`. Returns whether one stands there.
fn vary(
    instance: &mut Value,
    attributes: &[CAttribute],
    path: &str,
    depth: usize,
    change: Change,
    changed: &mut BTreeSet<String>,
) -> bool {
    let mut reached = false;
    for attribute in attributes {
        let (name, children) = match attribute {
            CAttribute::CMultipleAttribute(a) => (&a.rm_attribute_name, &a.children),
            CAttribute::CSingleAttribute(a) => (&a.rm_attribute_name, &a.children),
        };
        if instance.get(name).is_none() {
            continue;
        }
        if let (0, CAttribute::CMultipleAttribute(container)) = (depth, attribute) {
            reached = true;
            change(instance, container, &format!("{path}/{name}"), changed);
            continue;
        }
        let Some(value) = instance.get_mut(name) else {
            continue;
        };
        for (index, child) in children.iter().enumerate() {
            let Some(own) = object(child) else {
                continue;
            };
            let here = format!("{path}/{name}[{}]", own.id);
            if let Value::Array(members) = &mut *value {
                let Some(is_own) = stands_for(children, index) else {
                    continue;
                };
                for member in members.iter_mut().filter(|m| is_own(m)) {
                    reached |= vary(member, own.attributes, &here, depth - 1, change, changed);
                }
            } else if own.id.is_empty() || carries(value, own.id) {
                reached |= vary(value, own.attributes, &here, depth, change, changed);
            }
        }
    }
    reached
}

/// Whether `container` holds a child other than a single event that the
/// template makes mandatory.
fn holds_a_mandatory_node(container: &CMultipleAttribute) -> bool {
    let siblings = container.children.as_slice();
    siblings.iter().any(|child| match child {
        CObject::ArchetypeSlot(slot) => slot.occurrences.lower.unwrap_or(0) >= 1,
        _ => object(child).is_some_and(|own| {
            own.occurrences.lower.unwrap_or(0) >= 1 && !is_single_event(siblings, &own)
        }),
    })
}

/// Leaves out a container whose existence allows it, unless it has a mandatory
/// node, which the walk asks for all the same.
// TODO(#8687): leave those out too once it is decided what they answer.
fn leave_out(
    holder: &mut Value,
    container: &CMultipleAttribute,
    path: &str,
    changed: &mut BTreeSet<String>,
) {
    if container.existence.lower.unwrap_or(1) == 0
        && !holds_a_mandatory_node(container)
        && let Some(holder) = holder.as_object_mut()
        && holder.remove(&container.rm_attribute_name).is_some()
    {
        changed.insert(path.to_owned());
    }
}

/// Leaves out each member its occurrences and the cardinality let go.
fn thin_out(
    holder: &mut Value,
    container: &CMultipleAttribute,
    path: &str,
    changed: &mut BTreeSet<String>,
) {
    let Some(members) = holder
        .get_mut(&container.rm_attribute_name)
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    let least = usize::try_from(container.cardinality.interval.lower.unwrap_or(0)).unwrap_or(0);
    for (index, child) in container.children.iter().enumerate() {
        let (Some(own), Some(is_own)) = (object(child), stands_for(&container.children, index))
        else {
            continue;
        };
        let held = members.iter().filter(|m| is_own(m)).count();
        if own.occurrences.lower.unwrap_or(0) == 0
            && held > 0
            && members.len() - held >= least.max(1)
        {
            members.retain(|m| !is_own(m));
            changed.insert(format!("{path}[{},{:?}]", own.id, own.name));
        }
    }
}

/// Whether `bounds` allow `count`.
fn allows(bounds: &Intervalofinteger, count: usize) -> bool {
    bounds.upper_unbounded
        || bounds
            .upper
            .and_then(|upper| usize::try_from(upper).ok())
            .is_some_and(|upper| count <= upper)
}

/// Repeats each node its occurrences and the cardinality allow once more.
fn repeat(
    holder: &mut Value,
    container: &CMultipleAttribute,
    path: &str,
    changed: &mut BTreeSet<String>,
) {
    let Some(members) = holder
        .get_mut(&container.rm_attribute_name)
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    if container.cardinality.is_unique {
        return;
    }
    for (index, child) in container.children.iter().enumerate() {
        let (Some(own), Some(is_own)) = (object(child), stands_for(&container.children, index))
        else {
            continue;
        };
        let held = members.iter().filter(|m| is_own(m)).count();
        let Some(first) = members.iter().find(|m| is_own(m)).cloned() else {
            continue;
        };
        if allows(own.occurrences, held + 1)
            && allows(&container.cardinality.interval, members.len() + 1)
        {
            members.push(first);
            changed.insert(format!("{path}[{},{:?}]", own.id, own.name));
        }
    }
}

/// The findings on `record`, each as its kind, path and message.
fn findings(record: &Value, wt: &WebTemplate) -> BTreeSet<String> {
    validate_archetype_conformance(record, wt)
        .into_iter()
        .map(|m| format!("{:?} {}: {}", m.kind, m.path, m.message))
        .collect()
}

/// The findings `change` brings to the whole example of `opt`, and how many
/// places it changed.
fn brought(opt: &OperationalTemplate, wt: &WebTemplate, change: Change) -> (usize, Vec<String>) {
    let whole = example_composition(wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("{}: the example builds: {e}", wt.template_id));
    let before = findings(&whole, wt);
    let (mut places, mut refused) = (0, Vec::new());
    for depth in 0.. {
        let (mut record, mut changed) = (whole.clone(), BTreeSet::new());
        let attributes = &opt.definition.attributes;
        if !vary(&mut record, attributes, "", depth, change, &mut changed) {
            break;
        }
        places += changed.len();
        refused.extend(
            findings(&record, wt)
                .difference(&before)
                .map(|finding| format!("{} at depth {depth}: {finding}", wt.template_id)),
        );
    }
    (places, refused)
}

/// Asserts that `change` brings no finding to any vendored template of a
/// COMPOSITION, and returns how many templates and places it tried.
fn assert_allowed(change: Change) -> (usize, usize) {
    let (mut templates, mut places, mut refused) = (0, 0, Vec::new());
    for path in vendored() {
        let xml = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let Ok(opt) = opt14::from_xml(&xml) else {
            continue;
        };
        if opt.definition.rm_type_name != "COMPOSITION" {
            continue;
        }
        let Ok(wt) = build_web_template(&opt) else {
            continue;
        };
        let (changed, found) = brought(&opt, &wt, change);
        templates += 1;
        places += changed;
        refused.extend(found);
    }
    assert!(
        refused.is_empty(),
        "{} refused though allowed:\n{}",
        refused.len(),
        refused.join("\n")
    );
    (templates, places)
}

#[test]
fn every_optional_container_of_every_vendored_template_may_be_left_out() {
    let (templates, places) = assert_allowed(leave_out);
    println!("{templates} templates, {places} places changed");
    assert!(templates > 300, "{templates} templates");
    assert!(places > 1000, "{places} places changed");
}

#[test]
fn every_optional_node_of_every_vendored_template_may_be_left_out() {
    let (templates, places) = assert_allowed(thin_out);
    println!("{templates} templates, {places} places changed");
    assert!(templates > 300, "{templates} templates");
    assert!(places > 1000, "{places} places changed");
}

#[test]
fn every_repeatable_node_of_every_vendored_template_may_stand_once_more() {
    let (templates, places) = assert_allowed(repeat);
    println!("{templates} templates, {places} places changed");
    assert!(templates > 300, "{templates} templates");
    assert!(places > 1000, "{places} places changed");
}
