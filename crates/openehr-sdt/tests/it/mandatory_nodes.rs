// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! An instance without a node its template makes mandatory is refused.
//!
//! The bounds are read from the operational template itself, never from the
//! Web Template built of it, so a bound lost on the way is found (AOM 1.4
//! `master04-constraint_model_package.adoc` §occurrences).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use openehr_adl::adl14::convert::{ConvertConfig, parse_and_convert};
use openehr_adl::adl14::log::ConversionLog;
use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_its::opt14;
use openehr_its::opt14::types::{CAttribute, CObject};
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::Value;

use crate::common::{opt_dirs, opt_files};

// ── a medication order without its medicine ─────────────────────────────────

/// The CKM ADL 1.4 sources; `medication_order` states no occurrences for its
/// `ELEMENT[at0070]`, "Medication item".
const SOURCES: [&str; 2] = [
    include_str!(
        "../../../../corpus/archetypes/ckm/adl14/openEHR-EHR-COMPOSITION.encounter.v1.adl"
    ),
    include_str!(
        "../../../../corpus/archetypes/ckm/adl14/openEHR-EHR-INSTRUCTION.medication_order.v3.adl"
    ),
];

/// An encounter that holds one medication order.
const ORDER_TEMPLATE: &str = "\
template (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-COMPOSITION.t_order.v1.0.0

specialize
    openEHR-EHR-COMPOSITION.encounter.v1

language
    original_language = <[ISO_639-1::en]>

description
    lifecycle_state = <\"unmanaged\">
    original_author = <
        [\"name\"] = <\"FerroEHR\">
    >

definition
    COMPOSITION[at0000.1] matches {
        content matches {
            use_archetype INSTRUCTION[at0000.2, openEHR-EHR-INSTRUCTION.medication_order.v3]
        }
    }

terminology
    term_definitions = <
        [\"en\"] = <
            [\"at0000.1\"] = <
                text = <\"Medication\">
                description = <\"A medication encounter\">
            >
            [\"at0000.2\"] = <
                text = <\"Medication order\">
                description = <\"The order\">
            >
        >
    >
";

/// The Web Template of [`ORDER_TEMPLATE`] over the sources, `converted` to
/// ADL 2 first or held as published.
fn order_template(converted: bool) -> WebTemplate {
    let mut repo = ArchetypeRepository::default();
    for source in SOURCES {
        repo.insert(if converted {
            parse_and_convert(
                source,
                &ConvertConfig::default(),
                &mut ConversionLog::default(),
            )
            .unwrap_or_else(|e| panic!("convert: {e}"))
        } else {
            parse_artefact(source, Dialect::Adl14).unwrap_or_else(|e| panic!("parse: {e:?}"))
        });
    }
    let template =
        parse_artefact(ORDER_TEMPLATE, Dialect::Adl2).unwrap_or_else(|e| panic!("parse: {e:?}"));
    let opt = create_opt(&template, &repo).unwrap_or_else(|e| panic!("create_opt: {e}"));
    build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .unwrap_or_else(|e| panic!("web template: {e}"))
}

/// Takes every object at `node_id` out of the containers of `value`, and
/// returns how many it took.
fn take_nodes(value: &mut Value, node_id: &str) -> usize {
    match value {
        Value::Array(members) => {
            let before = members.len();
            members.retain(|m| m.get("archetype_node_id").and_then(Value::as_str) != Some(node_id));
            before - members.len()
                + members
                    .iter_mut()
                    .map(|m| take_nodes(m, node_id))
                    .sum::<usize>()
        }
        Value::Object(members) => members.values_mut().map(|m| take_nodes(m, node_id)).sum(),
        _ => 0,
    }
}

/// The conformance findings of an order whose medicine is left out.
fn findings_without_the_medicine(converted: bool) -> Vec<String> {
    let wt = order_template(converted);
    let mut order = example_composition(&wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example builds: {e}"));
    let at_medicine = |record: &Value| -> Vec<String> {
        validate_archetype_conformance(record, &wt)
            .into_iter()
            .filter(|m| m.path.contains("[at0070]"))
            .map(|m| format!("{:?} {}", m.kind, m.path))
            .collect()
    };
    assert_eq!(
        at_medicine(&order),
        Vec::<String>::new(),
        "the whole example conforms"
    );
    assert!(
        take_nodes(&mut order, "at0070") > 0,
        "the example names a medicine"
    );
    at_medicine(&order)
}

#[test]
fn an_order_without_its_medicine_is_refused_over_converted_archetypes() {
    let found = findings_without_the_medicine(true);
    assert!(found.iter().any(|f| f.starts_with("Required")), "{found:?}");
}

/// ADL 1.4 `master05-cadl.adoc` §Occurrences: "The default occurrences, if none
/// is mentioned, is `{1..1}`."
#[test]
fn an_order_without_its_medicine_is_refused_over_archetypes_as_published() {
    let found = findings_without_the_medicine(false);
    assert!(found.iter().any(|f| f.starts_with("Required")), "{found:?}");
}

/// Takes the attribute `name` out of every object of class `rm_type` under
/// `value`, and returns how many it took.
fn take_attribute(value: &mut Value, rm_type: &str, name: &str) -> usize {
    let own = value
        .as_object_mut()
        .filter(|object| object.get("_type").and_then(Value::as_str) == Some(rm_type))
        .and_then(|object| object.remove(name))
        .map_or(0, |_| 1);
    own + match value {
        Value::Array(members) => members
            .iter_mut()
            .map(|m| take_attribute(m, rm_type, name))
            .sum::<usize>(),
        Value::Object(members) => members
            .values_mut()
            .map(|m| take_attribute(m, rm_type, name))
            .sum(),
        _ => 0,
    }
}

/// An order in words alone is allowed, and so is a description without items:
/// the archetype states no existence for either container, and the reference
/// model lets both be absent, which its operational templates write out.
#[test]
fn an_order_without_an_optional_container_is_accepted() {
    for converted in [true, false] {
        let wt = order_template(converted);
        for (rm_type, attribute) in [("INSTRUCTION", "activities"), ("ITEM_TREE", "items")] {
            let mut order = example_composition(&wt, DetailLevel::Complete)
                .unwrap_or_else(|e| panic!("the example builds: {e}"));
            assert_eq!(validate_archetype_conformance(&order, &wt), []);
            assert!(
                take_attribute(&mut order, rm_type, attribute) > 0,
                "the example holds {attribute}"
            );
            assert_eq!(
                validate_archetype_conformance(&order, &wt),
                [],
                "{rm_type}.{attribute}, converted: {converted}"
            );
        }
    }
}

// ── every mandatory node of every vendored OPT 1.4 ──────────────────────────

/// The `archetype_node_id` an instance of `object` carries, with its attributes
/// and its least occurrences; `None` for an object no `archetype_node_id` names.
fn located(object: &CObject) -> Option<(&str, &[CAttribute], i32)> {
    let (id, attributes, occurrences) = match object {
        CObject::CArchetypeRoot(root) => (
            root.archetype_id.value.as_str(),
            root.attributes.as_slice(),
            &root.occurrences,
        ),
        CObject::CComplexObject(node) => (
            node.node_id.as_str(),
            node.attributes.as_slice(),
            &node.occurrences,
        ),
        _ => return None,
    };
    (!id.is_empty()).then(|| (id, attributes, occurrences.lower.unwrap_or(0)))
}

/// Whether `instance` carries the archetype node id `id`.
pub(super) fn carries(instance: &Value, id: &str) -> bool {
    instance.get("archetype_node_id").and_then(Value::as_str) == Some(id)
}

/// Takes the mandatory nodes at container depth `target` out of `instance`, an
/// object of `attributes` at `path`, and adds the path of each to `taken`.
/// Returns whether a container stands at that depth.
fn take_mandatory(
    instance: &mut Value,
    attributes: &[CAttribute],
    path: &str,
    depth: usize,
    target: usize,
    taken: &mut BTreeSet<String>,
) -> bool {
    let mut reached = false;
    for attribute in attributes {
        let (name, children, container) = match attribute {
            CAttribute::CMultipleAttribute(a) => (&a.rm_attribute_name, &a.children, true),
            CAttribute::CSingleAttribute(a) => (&a.rm_attribute_name, &a.children, false),
        };
        let Some(value) = instance.get_mut(name) else {
            continue;
        };
        for (index, child) in children.iter().enumerate() {
            let Some((id, below, least)) = located(child) else {
                continue;
            };
            // Siblings of one id differ by name, so removing by id says nothing.
            let alone = children
                .iter()
                .enumerate()
                .all(|(i, c)| i == index || located(c).is_none_or(|(other, ..)| other != id));
            if !alone {
                continue;
            }
            let here = format!("{path}/{name}[{id}]");
            let Value::Array(members) = &mut *value else {
                if carries(value, id) {
                    reached |= take_mandatory(value, below, &here, depth, target, taken);
                }
                continue;
            };
            if container && depth == target {
                reached = true;
                let before = members.len();
                if least >= 1 {
                    members.retain(|m| !carries(m, id));
                }
                if members.len() < before {
                    taken.insert(here);
                }
                continue;
            }
            for member in members.iter_mut().filter(|m| carries(m, id)) {
                reached |= take_mandatory(member, below, &here, depth + 1, target, taken);
            }
        }
    }
    reached
}

/// `path` with the name of each `[id,'Name']` predicate left out.
fn without_names(path: &str) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some((before, after)) = rest.split_once(",'") {
        out.push_str(before);
        rest = after
            .find("']")
            .and_then(|end| after.get(end + 1..))
            .unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// The mandatory nodes of `opt` whose absence the walk does not report, and how
/// many nodes were tried.
fn unreported(opt: &opt14::types::OperationalTemplate, wt: &WebTemplate) -> (usize, Vec<String>) {
    let whole = example_composition(wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("{}: the example builds: {e}", wt.template_id));
    let (mut tried, mut missed) = (0, Vec::new());
    for target in 0.. {
        let mut record = whole.clone();
        let mut taken = BTreeSet::new();
        if !take_mandatory(
            &mut record,
            &opt.definition.attributes,
            "",
            0,
            target,
            &mut taken,
        ) {
            break;
        }
        if !taken.is_empty() {
            let found: Vec<String> = validate_archetype_conformance(&record, wt)
                .into_iter()
                .filter(|m| m.kind == ValidationKind::Required)
                .map(|m| without_names(&m.path))
                .collect();
            tried += taken.len();
            missed.extend(
                taken
                    .into_iter()
                    .filter(|path| !found.iter().any(|f| f.starts_with(path.as_str())))
                    .map(|path| format!("{}: {path}", wt.template_id)),
            );
        }
    }
    (tried, missed)
}

/// Every vendored OPT 1.4 the reader and the builder take, of a COMPOSITION.
pub(super) fn vendored() -> Vec<PathBuf> {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/templates");
    let mut files = opt_files(&corpus);
    files.extend(opt_dirs().iter().flat_map(|dir| opt_files(dir)));
    files.sort();
    files.dedup();
    files
}

#[test]
fn every_mandatory_node_of_every_vendored_template_is_asked_for() {
    let (mut templates, mut tried, mut missed) = (0, 0, Vec::new());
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
        let (nodes, unasked) = unreported(&opt, &wt);
        templates += 1;
        tried += nodes;
        missed.extend(unasked);
    }
    println!(
        "{templates} templates, {tried} mandatory nodes, {} missed",
        missed.len()
    );
    assert!(
        missed.is_empty(),
        "{} not asked for:\n{}",
        missed.len(),
        missed.join("\n")
    );
    assert!(templates > 300, "{templates} templates");
    assert!(tried > 700, "{tried} mandatory nodes");
}

// ── the one event the Web Template folds away ───────────────────────────────

/// The `Virologischer Befund` template, whose one `EVENT[at0002]` is `{1..1}` and
/// is no node of the Web Template, holds an instance to exactly one.
#[test]
fn a_folded_event_keeps_its_occurrences() {
    let path = vendored()
        .into_iter()
        .find(|p| p.ends_with("Virologischer_Befund.opt"))
        .unwrap_or_else(|| panic!("the vendored template"));
    let xml = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read: {e}"));
    let opt = opt14::from_xml(&xml).unwrap_or_else(|e| panic!("parse: {e}"));
    let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("build: {e}"));
    let whole = example_composition(&wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example builds: {e}"));
    for (count, expected) in [
        (0, Some(ValidationKind::Required)),
        (1, None),
        (2, Some(ValidationKind::Occurrences)),
    ] {
        let mut record = whole.clone();
        let events = record
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .and_then(|content| {
                content
                    .iter_mut()
                    .find_map(|entry| entry.pointer_mut("/data/events"))
            })
            .and_then(Value::as_array_mut)
            .unwrap_or_else(|| panic!("the example holds an event"));
        let event = events
            .first()
            .cloned()
            .unwrap_or_else(|| panic!("the example holds an event"));
        *events = vec![event; count];
        let found = validate_archetype_conformance(&record, &wt)
            .into_iter()
            .find(|m| without_names(&m.path).ends_with("/events[at0002]"))
            .map(|m| m.kind);
        assert_eq!(found, expected, "{count} events");
    }
}
