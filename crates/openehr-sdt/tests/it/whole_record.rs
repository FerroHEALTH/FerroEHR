// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test assertions/diagnostics/fixtures"
)]
//! A simplified document holds the whole record or is refused, for every
//! template of the repository, ADL 1.4 and ADL 2.
//!
//! A read never leaves content out, and a write never keeps one of two values
//! for the same place. No openEHR spec governs either: our own design. The paths
//! themselves are ADL2 `master05-paths.adoc` and RM common master03 §LOCATABLE.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_its::json::{from_canonical_value, to_canonical_value};
use openehr_its::opt14;
use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::model::{class, is_a};
use openehr_sdt::flat::attribute_keys::attribute_key;
use openehr_sdt::flat::convert::{
    composition_from_flat, composition_from_structured, composition_to_flat,
    composition_to_structured, rm_to_flat, rm_to_flat_text, rm_to_structured_text,
};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::room::MAX_TEMPLATE_BYTES;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use serde_json::{Map, Value, json};

const NOW: &str = "2026-12-24T10:00:00Z";

/// The CKM archetypes, as CKM converts them to ADL 2.
const CKM_ADL2: &str = "corpus/archetypes/ckm/adl2-generated";

/// The directories holding ADL 2 compositions and what they are built from.
const ADL2: [&str; 3] = [
    "corpus/fixtures/adl2/opt",
    CKM_ADL2,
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

/// The Web Template of every ADL 2 COMPOSITION below `dir` that compiles, by file.
fn adl2_templates_in(dir: &str) -> Vec<(String, WebTemplate)> {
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
    parsed
        .iter()
        // The root class of a template is the one its artefact constrains, so
        // no other artefact is worth compiling.
        .filter(|(_, artefact)| artefact.definition().rm_type_name() == "COMPOSITION")
        // What does not compile is pinned by the gates of `openehr-adl`.
        .filter_map(|(name, artefact)| {
            let opt = create_opt(artefact, &repo).ok()?;
            let wt = build_web_template_v2_4(
                &opt.template,
                &opt.prohibited_attributes,
                MAX_TEMPLATE_BYTES,
            )
            .ok()?;
            Some((name.clone(), wt))
        })
        .collect()
}

/// The Web Template of every ADL 2 COMPOSITION that compiles, by file.
fn adl2_templates() -> Vec<(String, WebTemplate)> {
    let out: Vec<_> = ADL2.into_iter().flat_map(adl2_templates_in).collect();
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

/// `key` without the index of any of its steps.
fn unindexed(key: &str) -> String {
    let path = key.split('|').next().unwrap_or_default();
    let steps: Vec<_> = path
        .split('/')
        .map(|step| step.split(':').next().unwrap_or_default())
        .collect();
    steps.join("/")
}

/// The `_` families of `flat` whose attribute stands under its template node
/// too: Simplified Formats master04, "RM Attributes prefix", has `_` for an
/// attribute "not in template".
fn written_twice(flat: &Map<String, Value>, wt: &WebTemplate) -> Vec<String> {
    let mut paths = BTreeSet::new();
    for key in flat.keys() {
        let key = unindexed(key);
        let ends = key.match_indices('/').map(|(at, _)| at);
        paths.extend(ends.filter_map(|at| Some(key.get(..at)?.to_owned())));
        paths.insert(key);
    }
    let mut out = Vec::new();
    each_node(&wt.tree, &mut |node| {
        for child in &node.children {
            let attribute = child
                .aql_path
                .strip_prefix(node.aql_path.trim_end_matches('/'))
                .and_then(|rest| rest.trim_start_matches('/').split(['/', '[']).next())
                .unwrap_or_default();
            let class = node.rm_type.split('<').next().unwrap_or_default();
            let Some(row) = attribute_key(class, attribute).filter(|r| r.key.starts_with('_'))
            else {
                continue;
            };
            let family = format!("{}/{}", unindexed(&node.full_id), row.key);
            if paths.contains(&family) && paths.contains(&unindexed(&child.full_id)) {
                out.push(family);
            }
        }
    });
    out
}

/// A record made from a template goes to FLAT and STRUCTURED and back with each
/// of its elements and participations, and FLAT gives no attribute twice.
#[test]
fn a_record_of_every_template_keeps_each_element() {
    let (mut found, mut held, mut took_part) = (Vec::new(), 0_usize, 0_usize);
    for (file, wt) in every_template() {
        for level in [DetailLevel::Required, DetailLevel::Complete] {
            // A template no example can be made of is pinned by example_committable.rs.
            let Ok(record) = example_composition(&wt, level) else {
                continue;
            };
            let stored = sorted_elements(&record);
            held += stored.len();
            took_part += participations(&record).len();
            let flat = composition_to_flat(&record, &wt).and_then(|flat| {
                for family in written_twice(&flat, &wt) {
                    found.push(format!("{file}@{level:?}: {family} is written twice"));
                }
                composition_from_flat(&flat, &wt, NOW)
            });
            let structured = composition_to_structured(&record, &wt)
                .and_then(|doc| composition_from_structured(&doc, &wt, NOW));
            for (format, back) in [("FLAT", flat), ("STRUCTURED", structured)] {
                match back {
                    Ok(back) if participations(&back) != participations(&record) => {
                        found.push(format!(
                            "{file}@{level:?} {format}: {} participations came back of {}, or others",
                            participations(&back).len(),
                            participations(&record).len()
                        ));
                    }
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
    assert!(took_part > 0, "no template states a participation");
    assert_eq!(found, Vec::<String>::new());
}

/// The Web Template of the CKM archetype `name`, as CKM converts it to ADL 2;
/// it names no parent and no other archetype.
fn converted(name: &str) -> WebTemplate {
    let path = root().join(CKM_ADL2).join(name);
    let source = std::fs::read_to_string(&path).expect("the archetype reads");
    let archetype = parse_artefact(&source, Dialect::Adl2).expect("the archetype parses");
    let opt = create_opt(&archetype, &ArchetypeRepository::default()).expect("it compiles");
    build_web_template_v2_4(
        &opt.template,
        &opt.prohibited_attributes,
        MAX_TEMPLATE_BYTES,
    )
    .expect("the Web Template builds")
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
fn composer_beside(wt: &WebTemplate, stated: &[(&str, &str)], ctx: &[(&str, Value)]) -> Value {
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
    let record =
        composition_from_flat(&doc, wt, NOW).unwrap_or_else(|e| panic!("the document builds: {e}"));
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
    let wt = converted(REPORT);
    assert_eq!(
        composer_beside(
            &wt,
            &[("name", "Ada")],
            &[(name, bea.clone()), (id, json!("b-1"))]
        ),
        json!(["PARTY_IDENTIFIED", "Ada", null]),
        "another person's id is not taken"
    );
    assert_eq!(
        composer_beside(&wt, &[("name", "Ada")], &[(name, ada), (id, json!("a-1"))]),
        json!(["PARTY_IDENTIFIED", "Ada", "a-1"])
    );
    assert_eq!(
        composer_beside(&wt, &[("id", "a-1")], &[(name, bea.clone())]),
        json!(["PARTY_IDENTIFIED", "Bea", "a-1"])
    );
    assert_eq!(
        composer_beside(&wt, &[("id", "a-1")], &[(name, bea), (id, json!("b-1"))]),
        json!(["PARTY_IDENTIFIED", null, "a-1"])
    );
    assert_eq!(
        composer_beside(
            &wt,
            &[("name", "Ada")],
            &[(me, json!(true)), (id, json!("s-1"))]
        ),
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

/// Each PARTICIPATION below `v`, by attribute name and then by place.
fn participations(v: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    let mut open = vec![v];
    while let Some(next) = open.pop() {
        match next {
            Value::Object(members) => {
                if members.get("_type").and_then(Value::as_str) == Some("PARTICIPATION") {
                    out.push(next);
                }
                let by_name: BTreeMap<_, _> = members.iter().collect();
                open.extend(by_name.into_values().rev());
            }
            Value::Array(items) => open.extend(items.iter().rev()),
            _ => {}
        }
    }
    out
}

/// A template that constrains the function of the participations of its actions.
fn constrained_participations() -> WebTemplate {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/better/ZN - Vital Functions Encounter.opt");
    let xml = std::fs::read_to_string(&path).expect("the template reads");
    let opt = opt14::from_xml(&xml).expect("the template parses");
    build_web_template(&opt).expect("the Web Template builds")
}

fn coded(terminology: &str, code: &str, value: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": value,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": terminology},
            "code_string": code
        }
    })
}

/// Three participations with `function`: one with a mode, one with a related
/// performer, and one with every part, its time included.
fn whole_participations(function: &Value) -> Value {
    let identifier = |id: &str| {
        json!({
            "_type": "DV_IDENTIFIER",
            "id": id,
            "issuer": "Synthetic issuer",
            "assigner": "Synthetic assigner",
            "type": "Synthetic type"
        })
    };
    let related = json!({
        "_type": "PARTY_RELATED",
        "name": "Bea Synthetic",
        "identifiers": [identifier("s-1"), identifier("s-2")],
        "external_ref": {
            "_type": "PARTY_REF",
            "namespace": "synthetic",
            "type": "PERSON",
            "id": {"_type": "GENERIC_ID", "value": "s-3", "scheme": "local"}
        },
        "relationship": coded("openehr", "10", "mother")
    });
    let mode = coded("openehr", "216", "face-to-face communication");
    let moment = |value: &str| json!({"_type": "DV_DATE_TIME", "value": value});
    json!([
        {
            "_type": "PARTICIPATION",
            "function": function,
            "mode": mode,
            "performer": {"_type": "PARTY_IDENTIFIED", "identifiers": [identifier("s-4")]}
        },
        {"_type": "PARTICIPATION", "function": function, "performer": related},
        {
            "_type": "PARTICIPATION",
            "function": function,
            "mode": mode,
            "performer": related,
            "time": {
                "_type": "DV_INTERVAL",
                "lower": moment("2026-12-01T09:00:00Z"),
                "upper": moment("2026-12-01T09:30:00Z"),
                "lower_included": true,
                "upper_included": false,
                "lower_unbounded": false,
                "upper_unbounded": false
            }
        }
    ])
}

/// The object below `v` that holds the attribute `name`.
fn holder<'a>(v: &'a mut Value, name: &str) -> Option<&'a mut Value> {
    if v.get(name).is_some() {
        return Some(v);
    }
    match v {
        Value::Object(members) => members.values_mut().find_map(|m| holder(m, name)),
        Value::Array(items) => items.iter_mut().find_map(|i| holder(i, name)),
        _ => None,
    }
}

/// The complete record of [`constrained_participations`] with
/// [`whole_participations`] in its context and in its first action.
fn record_with_participations(wt: &WebTemplate) -> Value {
    let mut record = example_composition(wt, DetailLevel::Complete).expect("an example");
    let entry = holder(&mut record, "other_participations").expect("an entry states one");
    let function = entry["other_participations"][0]["function"].clone();
    entry["other_participations"] = whole_participations(&function);
    record["context"]["participations"] =
        whole_participations(&json!({"_type": "DV_TEXT", "value": "witness"}));
    let typed: Composition = from_canonical_value(&record).expect("the record is canonical");
    to_canonical_value(&typed)
}

/// RM common `participation.adoc`: what a participation states comes back equal
/// and once, in an entry whose template constrains it and in the context.
#[test]
fn each_part_of_a_participation_comes_back_once() {
    let wt = constrained_participations();
    let record = record_with_participations(&wt);
    let flat = composition_to_flat(&record, &wt).expect("the record goes to FLAT");
    let structured = composition_to_structured(&record, &wt).expect("it goes to STRUCTURED");
    for back in [
        composition_from_flat(&flat, &wt, NOW).expect("FLAT comes back"),
        composition_from_structured(&structured, &wt, NOW).expect("STRUCTURED comes back"),
    ] {
        assert_eq!(participations(&back), participations(&record));
    }
}

/// Simplified Formats master04, "RM Attributes prefix": `_` is for an attribute
/// "not in template". Master05 §`EVENT_CONTEXT` has the row `/_participation:i`.
#[test]
fn a_participation_the_template_constrains_stands_at_its_node() {
    let wt = constrained_participations();
    let flat = composition_to_flat(&record_with_participations(&wt), &wt).expect("FLAT");
    let holds = |part: &str| flat.keys().any(|key| key.contains(part));
    assert!(holds("/other_participations"), "the node of the template");
    assert!(!holds("/_other_participation"), "the family beside it");
    assert!(holds("/context/_participation:2|raw"), "the context");
}

/// No text makes the two places exclusive, and an entry has any number of
/// participations: one stated at each place is two.
#[test]
fn a_participation_at_the_node_and_one_in_the_family_are_two() {
    let wt = constrained_participations();
    let record = record_with_participations(&wt);
    let mut flat = composition_to_flat(&record, &wt).expect("the record goes to FLAT");
    let entry = flat
        .keys()
        .find_map(|key| Some(key.split_once("/other_participations")?.0.to_owned()))
        .expect("an entry states one");
    flat.insert(
        format!("{entry}/_other_participation:0|function"),
        json!("witness"),
    );
    flat.insert(
        format!("{entry}/_other_participation:0|name"),
        json!("Cy Synthetic"),
    );
    let back = composition_from_flat(&flat, &wt, NOW).expect("both are read");
    assert_eq!(
        participations(&back).len(),
        participations(&record).len() + 1
    );
}
