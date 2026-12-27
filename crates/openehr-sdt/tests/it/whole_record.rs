// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! A simplified document holds the whole record or is refused, for every
//! template of the repository, ADL 1.4 and ADL 2.
//!
//! A read never leaves content out, and a write never keeps one of two values
//! for the same place. No openEHR spec governs either: our own design. The paths
//! themselves are ADL2 `master05-paths.adoc` and RM common master03 §LOCATABLE.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_its::json::from_canonical_value;
use openehr_its::opt14;
use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::model::{class, is_a};
use openehr_sdt::flat::convert::{
    composition_from_flat, composition_from_structured, composition_to_flat,
    composition_to_structured, rm_to_flat, rm_to_flat_text, rm_to_structured_text,
};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use serde_json::{Map, Value, json};

const NOW: &str = "2026-12-24T10:00:00Z";

/// The directories holding ADL 2 compositions and what they are built from.
const ADL2: [&str; 3] = [
    "corpus/fixtures/adl2/opt",
    "corpus/archetypes/ckm/adl2-generated",
    "corpus/archetypes/adl2/ckm-2013-12-09",
];

/// The directories holding ADL 1.4 operational templates.
const ADL14: [&str; 3] = [
    "corpus/templates",
    "corpus/fixtures",
    "crates/openehr-sdt/tests/fixtures",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The files with `extension` below `dir`, sorted.
fn files(dir: &str, extension: &str) -> Vec<PathBuf> {
    let (mut out, mut open) = (Vec::new(), vec![root().join(dir)]);
    while let Some(dir) = open.pop() {
        let entries =
            std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
        for path in entries.flatten().map(|e| e.path()) {
            if path.is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|x| x == extension) {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn label(path: &Path) -> String {
    path.file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned())
}

/// The Web Template of every ADL 2 COMPOSITION that compiles, by file.
fn adl2_templates() -> Vec<(String, WebTemplate)> {
    let mut out = Vec::new();
    for dir in ADL2 {
        let parsed: Vec<_> = files(dir, "adls")
            .iter()
            .filter_map(|path| {
                let source = std::fs::read_to_string(path).ok()?;
                Some((label(path), parse_artefact(&source, Dialect::Adl2).ok()?))
            })
            .collect();
        let mut repo = ArchetypeRepository::default();
        for (_, artefact) in &parsed {
            repo.insert(artefact.clone());
        }
        for (name, artefact) in parsed {
            // What does not compile is pinned by the gates of `openehr-adl`.
            let Ok(opt) = create_opt(&artefact, &repo) else {
                continue;
            };
            if let Ok(wt) = build_web_template_v2_4(&opt.template, &opt.prohibited_attributes)
                && wt.tree.rm_type == "COMPOSITION"
            {
                out.push((name, wt));
            }
        }
    }
    assert!(out.len() >= 30, "only {} ADL 2 compositions", out.len());
    out
}

/// The Web Template of every ADL 1.4 COMPOSITION template, by file.
fn adl14_templates() -> Vec<(String, WebTemplate)> {
    let mut out: BTreeMap<String, (String, WebTemplate)> = BTreeMap::new();
    for path in ADL14.iter().flat_map(|dir| files(dir, "opt")) {
        let Ok(xml) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(opt) = opt14::from_xml(&xml)
            && let Ok(wt) = build_web_template(&opt)
            && wt.tree.rm_type == "COMPOSITION"
        {
            out.entry(wt.template_id.clone())
                .or_insert_with(|| (label(&path), wt));
        }
    }
    assert!(out.len() > 100, "only {} ADL 1.4 templates", out.len());
    out.into_values().collect()
}

fn every_template() -> Vec<(String, WebTemplate)> {
    let mut out = adl2_templates();
    out.extend(adl14_templates());
    out
}

fn each_node<'a>(node: &'a WebTemplateNode, visit: &mut impl FnMut(&'a WebTemplateNode)) {
    visit(node);
    for child in &node.children {
        each_node(child, visit);
    }
}

/// Only a `LOCATABLE` records an `archetype_node_id`, so only its step may ask
/// for one.
#[test]
fn no_path_asks_for_an_id_its_class_cannot_have() {
    let mut found = Vec::new();
    for (file, wt) in every_template() {
        each_node(&wt.tree, &mut |node| {
            let base = node.rm_type.split('<').next().unwrap_or_default();
            let judged = class(base).is_some() && !is_a(base, "LOCATABLE");
            if judged && node.aql_path.ends_with(']') {
                found.push(format!("{file}: {} at {}", node.rm_type, node.aql_path));
            }
        });
    }
    assert_eq!(found, Vec::<String>::new());
}

/// A composition has one context, which master05 §`EVENT_CONTEXT` addresses as
/// `<composition>/context`.
#[test]
fn a_template_has_at_most_one_context_and_it_is_named_context() {
    for (file, wt) in every_template() {
        let contexts: Vec<_> = wt
            .tree
            .children
            .iter()
            .filter(|c| c.rm_type == "EVENT_CONTEXT")
            .map(|c| (c.id.as_str(), c.aql_path.as_str()))
            .collect();
        assert!(
            contexts.is_empty() || contexts == [("context", "/context")],
            "{file}: {contexts:?}"
        );
    }
}

/// The class and node id of each ELEMENT below `v`, with the class of its value.
fn elements(v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(members) => {
            let text = |pointer: &str| {
                v.pointer(pointer)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            if text("/_type") == "ELEMENT" {
                out.push((text("/archetype_node_id"), text("/value/_type")));
            }
            members.values().for_each(|m| elements(m, out));
        }
        Value::Array(items) => items.iter().for_each(|i| elements(i, out)),
        _ => {}
    }
}

fn sorted_elements(composition: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    elements(composition, &mut out);
    out.sort();
    out
}

/// A record made from a template goes to FLAT and STRUCTURED and back with each
/// of its elements.
#[test]
fn a_record_of_every_template_keeps_each_element() {
    let (mut found, mut held) = (Vec::new(), 0_usize);
    for (file, wt) in every_template() {
        for level in [DetailLevel::Required, DetailLevel::Complete] {
            // A template no example can be made of is pinned by example_committable.rs.
            let Ok(record) = example_composition(&wt, level) else {
                continue;
            };
            let stored = sorted_elements(&record);
            held += stored.len();
            let flat = composition_to_flat(&record, &wt)
                .and_then(|flat| composition_from_flat(&flat, &wt, NOW));
            let structured = composition_to_structured(&record, &wt)
                .and_then(|doc| composition_from_structured(&doc, &wt, NOW));
            for (format, back) in [("FLAT", flat), ("STRUCTURED", structured)] {
                match back {
                    Ok(back) if sorted_elements(&back) == stored => {}
                    Ok(back) => found.push(format!(
                        "{file}@{level:?} {format}: {} elements came back of {}",
                        sorted_elements(&back).len(),
                        stored.len()
                    )),
                    Err(e) => found.push(format!("{file}@{level:?} {format}: {e}")),
                }
            }
        }
    }
    assert!(held > 1000, "only {held} elements");
    assert_eq!(found, Vec::<String>::new());
}

/// The Web Template of the CKM archetype `name`, as CKM converts it to ADL 2.
fn converted(name: &str) -> WebTemplate {
    adl2_templates()
        .into_iter()
        .find(|(file, _)| file == name)
        .unwrap_or_else(|| panic!("{name} compiles"))
        .1
}

const REPORT: &str = "openEHR-EHR-COMPOSITION.report.v1.adls";

fn report_flat() -> Map<String, Value> {
    let Value::Object(flat) = json!({
        "ctx/language": "en",
        "ctx/territory": "NL",
        "ctx/composer_name": "Dr. Ada Synthetic",
        "report/context/start_time": "2026-12-01T09:00:00Z",
        "report/context/setting|code": "229",
        "report/context/_health_care_facility|name": "Synthetic Clinic",
        "report/context/_participation:0|function": "reviewer",
        "report/context/_participation:0|name": "Nurse Synthetic",
        "report/context/report_id": "R-1",
        "report/context/status": "final",
    }) else {
        panic!("an object");
    };
    flat
}

/// Every value of the context lands in the one `context`, and each comes back.
#[test]
fn the_context_of_a_converted_composition_holds_every_value() {
    let wt = converted(REPORT);
    let record = composition_from_flat(&report_flat(), &wt, NOW)
        .unwrap_or_else(|e| panic!("the document builds: {e}"));
    let context = &record["context"];
    assert_eq!(context["start_time"]["value"], "2026-12-01T09:00:00Z");
    assert_eq!(context["setting"]["defining_code"]["code_string"], "229");
    assert_eq!(context["health_care_facility"]["name"], "Synthetic Clinic");
    assert_eq!(
        context["participations"][0]["performer"]["name"],
        "Nurse Synthetic"
    );
    assert_eq!(
        sorted_elements(&context["other_context"]),
        [
            ("at0002".to_owned(), "DV_TEXT".to_owned()),
            ("at0005".to_owned(), "DV_TEXT".to_owned()),
        ]
    );
    let read =
        composition_to_flat(&record, &wt).unwrap_or_else(|e| panic!("the record reads: {e}"));
    assert_eq!(read["report/context/report_id"], "R-1");
    // The archetype writes no occurrences for Status, so it may repeat and is read with its index
    // (AOM2 master04.5 §Occurrences inferencing rules, Simplified Formats master04 §Instance Indexing).
    assert_eq!(read["report/context/status:0"], "final");
    assert_eq!(read.get("report/context/status"), None);
    let again = composition_from_flat(&read, &wt, NOW)
        .unwrap_or_else(|e| panic!("what was read builds: {e}"));
    assert_eq!(again["context"], record["context"]);
}

/// A client that writes no index for a node that may repeat means its first
/// instance. Simplified Formats master04 §Instance Indexing says how instances
/// are indexed and nothing of a key without one: our own design.
#[test]
fn a_key_without_an_index_is_the_first_instance() {
    let wt = converted(REPORT);
    let built = |flat: &Map<String, Value>| {
        composition_from_flat(flat, &wt, NOW).unwrap_or_else(|e| panic!("the document builds: {e}"))
    };
    let without = report_flat();
    let mut with = report_flat();
    let status = with
        .remove("report/context/status")
        .unwrap_or_else(|| panic!("the document has a status"));
    with.insert("report/context/status:0".to_owned(), status);
    assert_eq!(built(&without)["context"], built(&with)["context"]);

    with.insert("report/context/status:1".to_owned(), json!("amended"));
    let record = built(&with);
    let read =
        composition_to_flat(&record, &wt).unwrap_or_else(|e| panic!("the record reads: {e}"));
    assert_eq!(read["report/context/status:0"], "final");
    assert_eq!(read["report/context/status:1"], "amended");
}

/// The record of [`report_flat`] with a CLUSTER in the open slot of its context.
fn report_with_a_filled_slot(wt: &WebTemplate) -> Value {
    let mut record = composition_from_flat(&report_flat(), wt, NOW)
        .unwrap_or_else(|e| panic!("the document builds: {e}"));
    let text = |value: &str| json!({"_type": "DV_TEXT", "value": value});
    record
        .pointer_mut("/context/other_context/items")
        .and_then(Value::as_array_mut)
        .unwrap_or_else(|| panic!("the context has items"))
        .push(json!({
            "_type": "CLUSTER",
            "name": text("Synthetic extension"),
            "archetype_node_id": "openEHR-EHR-CLUSTER.synthetic_extension.v1",
            "archetype_details": {
                "_type": "ARCHETYPED",
                "archetype_id": {
                    "_type": "ARCHETYPE_ID",
                    "value": "openEHR-EHR-CLUSTER.synthetic_extension.v1"
                },
                "rm_version": "1.1.0"
            },
            "items": [{
                "_type": "ELEMENT",
                "name": text("Synthetic item"),
                "archetype_node_id": "at0001",
                "value": text("kept")
            }]
        }));
    record
}

/// The filler of an open slot has no node in the Web Template, so a simplified
/// read of its record is refused and names it once, beside every other content
/// without a path.
#[test]
fn a_filled_open_slot_refuses_the_simplified_read() {
    let wt = converted(REPORT);
    let mut record = report_with_a_filled_slot(&wt);
    if let Some(Value::Array(items)) = record.pointer_mut("/context/other_context/items") {
        items.push(json!({
            "_type": "ELEMENT",
            "name": {"_type": "DV_TEXT", "value": "Synthetic stray"},
            "archetype_node_id": "at0099",
            "value": {"_type": "DV_TEXT", "value": "kept too"}
        }));
    }
    let expected = [
        "/context/other_context/items[3]",
        "/context/other_context/items[4]",
    ];
    let typed: Composition =
        from_canonical_value(&record).unwrap_or_else(|e| panic!("the record is canonical: {e}"));
    let refusals = [
        composition_to_flat(&record, &wt).map(drop),
        composition_to_structured(&record, &wt).map(drop),
        rm_to_flat(&typed, &wt).map(drop),
        rm_to_flat_text(&typed, &wt).map(drop),
        rm_to_structured_text(&typed, &wt).map(drop),
    ];
    for refusal in refusals {
        match refusal {
            Err(FlatError::ContentWithoutPath { paths, .. }) => {
                assert_eq!(paths, expected);
            }
            other => panic!("the read is refused, got {other:?}"),
        }
    }
}

/// The report with a composer stated at its path, beside `ctx`.
fn composer_beside(stated: &[(&str, &str)], ctx: &[(&str, Value)]) -> Value {
    let mut doc = report_flat();
    doc.remove("ctx/composer_name");
    doc.insert("ctx/id_namespace".to_owned(), json!("staff"));
    doc.insert("ctx/id_scheme".to_owned(), json!("local"));
    for (suffix, value) in stated {
        doc.insert(format!("report/composer|{suffix}"), json!(value));
    }
    for (key, value) in ctx {
        doc.insert(format!("ctx/{key}"), value.clone());
    }
    let record = composition_from_flat(&doc, &converted(REPORT), NOW)
        .unwrap_or_else(|e| panic!("the document builds: {e}"));
    json!([
        record.pointer("/composer/_type"),
        record.pointer("/composer/name"),
        record.pointer("/composer/external_ref/id/value"),
    ])
}

/// The `ctx/` keys "set default values in the rm-tree" (master06): they complete
/// the stated composer and never replace it, nor give one person another's id.
#[test]
fn a_ctx_composer_completes_the_stated_one_and_never_replaces_it() {
    let (name, id, me) = ("composer_name", "composer_id", "composer_self");
    let (ada, bea) = (json!("Ada"), json!("Bea"));
    assert_eq!(
        composer_beside(
            &[("name", "Ada")],
            &[(name, bea.clone()), (id, json!("b-1"))]
        ),
        json!(["PARTY_IDENTIFIED", "Ada", null]),
        "another person's id is not taken"
    );
    assert_eq!(
        composer_beside(&[("name", "Ada")], &[(name, ada), (id, json!("a-1"))]),
        json!(["PARTY_IDENTIFIED", "Ada", "a-1"])
    );
    assert_eq!(
        composer_beside(&[("id", "a-1")], &[(name, bea.clone())]),
        json!(["PARTY_IDENTIFIED", "Bea", "a-1"])
    );
    assert_eq!(
        composer_beside(&[("id", "a-1")], &[(name, bea), (id, json!("b-1"))]),
        json!(["PARTY_IDENTIFIED", null, "a-1"])
    );
    assert_eq!(
        composer_beside(&[("name", "Ada")], &[(me, json!(true)), (id, json!("s-1"))]),
        json!(["PARTY_IDENTIFIED", "Ada", null])
    );
}

/// Every other attribute a `ctx/` key fills keeps the value the document states;
/// a stated list takes no entry of the default one, for a default holds for the
/// attribute (master06 §Participation says "the default for
/// `EVENT_CONTEXT.participations`" and nothing on adding).
#[test]
fn what_the_context_states_stands_beside_its_ctx_keys() {
    let wt = converted(REPORT);
    let mut doc = report_flat();
    doc.insert(
        "report/context/_end_time".to_owned(),
        json!("2026-12-01T10:00:00Z"),
    );
    doc.insert("report/context/_location".to_owned(), json!("Room 1"));
    doc.insert("report/territory|code".to_owned(), json!("BE"));
    let stated = composition_from_flat(&doc, &wt, NOW)
        .unwrap_or_else(|e| panic!("the document builds: {e}"));
    for (key, value) in [
        ("time", "2020-01-01T00:00:00Z"),
        ("end_time", "2020-01-01T01:00:00Z"),
        ("location", "Room 2"),
        ("setting", "225"),
        ("health_care_facility|name", "Another Clinic"),
        ("participation_name:0", "Another Nurse"),
        ("participation_function:0", "performer"),
    ] {
        doc.insert(format!("ctx/{key}"), json!(value));
    }
    let beside = composition_from_flat(&doc, &wt, NOW)
        .unwrap_or_else(|e| panic!("the document builds: {e}"));
    assert_eq!(beside["context"], stated["context"]);
    assert_eq!(beside["territory"]["code_string"], "BE");
}

/// A canonical value of `rm_type`, for the types a pair of alternatives needs.
fn raw_value(rm_type: &str) -> Option<Value> {
    Some(match rm_type {
        "DV_TEXT" => json!({"_type": "DV_TEXT", "value": "synthetic"}),
        "DV_COUNT" => json!({"_type": "DV_COUNT", "magnitude": 1}),
        "DV_BOOLEAN" => json!({"_type": "DV_BOOLEAN", "value": true}),
        "DV_DATE" => json!({"_type": "DV_DATE", "value": "2026-12-01"}),
        "DV_DATE_TIME" => json!({"_type": "DV_DATE_TIME", "value": "2026-12-01T09:00:00Z"}),
        "DV_QUANTITY" => json!({"_type": "DV_QUANTITY", "magnitude": 1.0, "units": "1"}),
        "DV_CODED_TEXT" => json!({
            "_type": "DV_CODED_TEXT",
            "value": "synthetic",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "local"},
                "code_string": "at0001"
            }
        }),
        _ => return None,
    })
}

fn with_context(entries: impl IntoIterator<Item = (String, Value)>) -> Map<String, Value> {
    let mut doc = Map::new();
    doc.insert("ctx/language".to_owned(), json!("en"));
    doc.insert("ctx/territory".to_owned(), json!("NL"));
    doc.insert("ctx/composer_name".to_owned(), json!("Dr. Ada Synthetic"));
    doc.extend(entries);
    doc
}

/// Two alternatives of one ELEMENT are two values for one place, in every
/// template that offers a choice.
#[test]
fn two_alternatives_of_one_element_are_refused() {
    let (mut found, mut pairs) = (Vec::new(), 0_usize);
    for (file, wt) in every_template() {
        each_node(&wt.tree, &mut |node| {
            if node.rm_type != "ELEMENT" {
                return;
            }
            let mut offered = node
                .children
                .iter()
                .filter_map(|c| Some((c, raw_value(&c.rm_type)?)));
            let Some((first, one)) = offered.next() else {
                return;
            };
            let Some((second, two)) = offered.find(|(c, _)| c.aql_path == first.aql_path) else {
                return;
            };
            pairs += 1;
            let doc = with_context([
                (format!("{}|raw", first.full_id), one),
                (format!("{}|raw", second.full_id), two),
            ]);
            match composition_from_flat(&doc, &wt, NOW) {
                Err(FlatError::TwoValues { .. }) => {}
                other => found.push(format!("{file}: {}: {other:?}", node.full_id)),
            }
        });
    }
    assert!(pairs > 10, "only {pairs} choices");
    assert_eq!(found, Vec::<String>::new());
}

/// The typed and the polymorphic id of one alternative name one place.
#[test]
fn both_ids_of_one_alternative_are_refused() {
    let mut checked = 0_usize;
    for (file, wt) in every_template() {
        each_node(&wt.tree, &mut |node| {
            for child in &node.children {
                let (Some(alt), Some(raw)) = (&child.alt_json_id, raw_value(&child.rm_type)) else {
                    continue;
                };
                if node.children.iter().any(|c| c.id == *alt) {
                    continue;
                }
                checked += 1;
                let doc = with_context([
                    (format!("{}|raw", child.full_id), raw.clone()),
                    (format!("{}/{alt}|raw", node.full_id), raw),
                ]);
                let built = composition_from_flat(&doc, &wt, NOW);
                assert!(
                    matches!(built, Err(FlatError::TwoValues { .. })),
                    "{file}: {}: {built:?}",
                    child.full_id
                );
            }
        });
    }
    assert!(checked > 10, "only {checked} alternatives");
}

/// A second occurrence of a node that stands at a single-valued attribute has
/// no place of its own.
#[test]
fn a_second_occurrence_at_a_single_valued_attribute_is_refused() {
    let wt = converted(REPORT);
    let mut doc = report_flat();
    doc.insert("report/context:1/status".to_owned(), json!("draft"));
    match composition_from_flat(&doc, &wt, NOW) {
        Err(FlatError::TwoValues { place, .. }) => assert_eq!(place, "/context"),
        other => panic!("the second value is refused, got {other:?}"),
    }
}

/// `|raw` carries a node whole, so a value beside it has no place.
#[test]
fn a_raw_container_beside_other_values_is_refused() {
    let wt = converted(REPORT);
    let record = composition_from_flat(&report_flat(), &wt, NOW)
        .unwrap_or_else(|e| panic!("the document builds: {e}"));
    let mut doc = report_flat();
    doc.insert("report/context|raw".to_owned(), record["context"].clone());
    match composition_from_flat(&doc, &wt, NOW) {
        Err(FlatError::InvalidRaw { path, .. }) => assert_eq!(path, "report/context"),
        other => panic!("the value beside |raw is refused, got {other:?}"),
    }
}

/// Each PARTICIPATION below `v`, in the order it stands there.
fn participations<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(members) => {
            if members.get("_type").and_then(Value::as_str) == Some("PARTICIPATION") {
                out.push(v);
            }
            members.values().for_each(|m| participations(m, out));
        }
        Value::Array(items) => items.iter().for_each(|i| participations(i, out)),
        _ => {}
    }
}

/// RM common `participation.adoc`: `performer` is 1..1. A template that
/// constrains a participation without naming its performer keeps who took part.
#[test]
fn a_participation_of_a_template_keeps_its_performer() {
    let (file, wt) = every_template()
        .into_iter()
        .find(|(file, _)| file.ends_with("ZN - Vital Functions Encounter.opt"))
        .expect("the corpus holds the template");
    let record = example_composition(&wt, DetailLevel::Complete).expect("an example");
    let mut stored = Vec::new();
    participations(&record, &mut stored);
    assert!(!stored.is_empty(), "{file} states a participation");
    let flat = composition_to_flat(&record, &wt).expect("the record goes to FLAT");
    let back = composition_from_flat(&flat, &wt, NOW).expect("FLAT comes back");
    let mut kept = Vec::new();
    participations(&back, &mut kept);
    let performers =
        |all: &[&Value]| -> Vec<Value> { all.iter().map(|p| p["performer"].clone()).collect() };
    assert_eq!(performers(&kept), performers(&stored));
}
