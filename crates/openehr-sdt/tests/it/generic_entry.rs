// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test assertions/diagnostics/fixtures"
)]
//! A template over a `GENERIC_ENTRY` in the web template, FLAT and STRUCTURED.
//!
//! RM integration `master02-integration_package.adoc` §Overview: the class is
//! "a sibling of `SECTION` and `ENTRY`" and holds "no hard-wired attributes at
//! all, only one generic attribute, `_data_`", an `ITEM` from RM 1.2.0 on
//! (SPECRM-18). So it has no `subject`, `language` or `encoding`.
//!
//! Carrier: `minimal_evaluation.opt`, its EVALUATION made a `GENERIC_ENTRY` and
//! its `ITEM_TREE` a `CLUSTER`.

use openehr_its::opt14;
use openehr_rm::prelude::Composition;
use openehr_sdt::flat::convert::{
    composition_from_flat, composition_from_structured, composition_to_flat,
    composition_to_structured,
};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use openehr_sdt::rm_instance::validate_composition;
use serde_json::{Value, json};

const NOW: &str = "2026-12-28T10:00:00Z";
const QUANTITY: &str = "/quantity|magnitude";

fn web_template() -> WebTemplate {
    let xml =
        include_str!("../../../../corpus/fixtures/service/knowledge/opt/minimal_evaluation.opt")
            .replace("EVALUATION", "GENERIC_ENTRY")
            .replace("ITEM_TREE", "CLUSTER");
    let opt = opt14::from_xml(&xml).unwrap_or_else(|e| panic!("parse OPT: {e}"));
    build_web_template(&opt).unwrap_or_else(|e| panic!("build WT: {e}"))
}

fn node<'a>(at: &'a WebTemplateNode, rm_type: &str) -> Option<&'a WebTemplateNode> {
    if at.rm_type == rm_type {
        return Some(at);
    }
    at.children.iter().find_map(|child| node(child, rm_type))
}

/// The canonical COMPOSITION of one `GENERIC_ENTRY` holding a weight.
fn composition() -> Value {
    let mut composition: Value = serde_json::from_str(include_str!(
        "../../../openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/minimal_evaluation.json"
    ))
    .unwrap_or_else(|e| panic!("the fixture is JSON: {e}"));
    let mut data = composition["content"][0]["data"].take();
    data["_type"] = json!("CLUSTER");
    composition["content"] = json!([{
        "_type": "GENERIC_ENTRY",
        "name": { "_type": "DV_TEXT", "value": "Minimal" },
        "archetype_node_id": "openEHR-EHR-GENERIC_ENTRY.minimal.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.2.0",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                "value": "openEHR-EHR-GENERIC_ENTRY.minimal.v1" } },
        "data": data
    }]);
    composition
}

/// What a built COMPOSITION has to be: its one entry `data` and no attribute of
/// an ENTRY, valid under the RM and its template.
fn assert_whole(built: &Value, wt: &WebTemplate) {
    let entry = &built["content"][0];
    assert_eq!(entry["_type"], "GENERIC_ENTRY", "{built:#}");
    for absent in ["subject", "language", "encoding"] {
        assert!(entry.get(absent).is_none(), "{absent}: {entry:#}");
    }
    assert_eq!(entry["data"]["_type"], "CLUSTER", "{entry:#}");
    assert_eq!(
        entry["data"]["items"][0]["value"]["magnitude"],
        json!(78.5),
        "{entry:#}"
    );
    if let Err(e) = openehr_its::json::from_canonical_value::<Composition>(built) {
        panic!("the built COMPOSITION decodes: {e}");
    }
    let findings = validate_composition(built, wt);
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn the_web_template_offers_no_entry_attribute_on_a_generic_entry() {
    let wt = web_template();
    let Some(entry) = node(&wt.tree, "GENERIC_ENTRY") else {
        panic!("a GENERIC_ENTRY node: {:#?}", wt.tree);
    };
    let ids: Vec<&str> = entry.children.iter().map(|c| c.id.as_str()).collect();
    for absent in ["subject", "language", "encoding"] {
        assert!(!ids.contains(&absent), "{ids:?}");
    }
}

#[test]
fn a_generic_entry_round_trips_through_flat_and_structured() {
    let wt = web_template();
    let flat =
        composition_to_flat(&composition(), &wt).unwrap_or_else(|e| panic!("FLAT is written: {e}"));
    assert!(
        flat.iter()
            .any(|(key, value)| key.ends_with(QUANTITY) && *value == json!(78.5)),
        "{flat:#?}"
    );
    let built =
        composition_from_flat(&flat, &wt, NOW).unwrap_or_else(|e| panic!("FLAT builds: {e}"));
    assert_whole(&built, &wt);

    let structured = composition_to_structured(&composition(), &wt)
        .unwrap_or_else(|e| panic!("STRUCTURED is written: {e}"));
    let built = composition_from_structured(&structured, &wt, NOW)
        .unwrap_or_else(|e| panic!("STRUCTURED builds: {e}"));
    assert_whole(&built, &wt);
}

/// ITS-REST `simplified_formats` master05 has no `subject` below a
/// `GENERIC_ENTRY`, so a document that states one is refused, never read past.
#[test]
fn an_entry_attribute_on_a_generic_entry_is_refused() {
    let wt = web_template();
    let mut flat =
        composition_to_flat(&composition(), &wt).unwrap_or_else(|e| panic!("FLAT is written: {e}"));
    let Some(entry) = flat
        .keys()
        .find(|key| key.ends_with(QUANTITY))
        .and_then(|key| key.split('/').nth(1))
        .map(str::to_owned)
    else {
        panic!("the entry is written: {flat:#?}");
    };
    let root = &wt.tree.id;
    flat.insert(format!("{root}/{entry}/language|code"), json!("en"));
    flat.insert(
        format!("{root}/{entry}/language|terminology"),
        json!("ISO_639-1"),
    );
    if let Ok(built) = composition_from_flat(&flat, &wt, NOW) {
        panic!("a GENERIC_ENTRY has no language: {built:#}");
    }
}
