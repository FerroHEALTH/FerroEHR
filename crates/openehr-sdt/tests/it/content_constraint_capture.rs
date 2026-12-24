// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `WebTemplate` builder captures the leaf content constraints the
//! validation walk enforces: `C_DV_QUANTITY.property`, an explicit-`local`
//! closed `C_CODE_PHRASE`, and nothing for an unbound `CONSTRAINT_REF` (AOM 1.4
//! `c_quantity.adoc`, `c_coded_text.adoc`, §Reference Objects).

#![expect(clippy::panic, reason = "test assertions/diagnostics")]

use std::path::PathBuf;

use openehr_its::opt14;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplateNode;

fn templates_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/templates")
}

fn build(opt_file: &str) -> WebTemplateNode {
    let xml = std::fs::read_to_string(templates_dir().join(opt_file))
        .unwrap_or_else(|e| panic!("read {opt_file}: {e}"));
    let opt = opt14::from_xml(&xml).unwrap_or_else(|e| panic!("opt14 parse {opt_file}: {e}"));
    build_web_template(&opt)
        .unwrap_or_else(|e| panic!("build_web_template {opt_file}: {e}"))
        .tree
}

/// First node (depth-first) whose `rm_type` starts with `rm`.
fn find_by_rm<'a>(n: &'a WebTemplateNode, rm: &str) -> Option<&'a WebTemplateNode> {
    if n.rm_type.starts_with(rm) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find_by_rm(c, rm))
}

/// Every node (depth-first) whose `rm_type` starts with `rm`.
fn all_by_rm<'a>(n: &'a WebTemplateNode, rm: &str, out: &mut Vec<&'a WebTemplateNode>) {
    if n.rm_type.starts_with(rm) {
        out.push(n);
    }
    for c in &n.children {
        all_by_rm(c, rm, out);
    }
}

#[test]
fn c_dv_quantity_property_captured() {
    // `quantity_property.opt`: C_DV_QUANTITY property=openehr::122 (Length),
    // no enumerated unit list — so the property is the sole units constraint.
    let tree = build("quantity_property.opt");
    let q = find_by_rm(&tree, "DV_QUANTITY").expect("a DV_QUANTITY leaf node");
    assert_eq!(
        q.quantity_property.as_deref(),
        Some("122"),
        "the C_DV_QUANTITY property code must be captured for units enforcement"
    );
}

/// Whether the constraint of `n` names `terminology`.
fn names(n: &WebTemplateNode, terminology: &str) -> bool {
    n.coded_terminologies
        .as_ref()
        .is_some_and(|named| named.iter().any(|t| t == terminology))
}

#[test]
fn c_code_phrase_explicit_local_captured() {
    // Every C_CODE_PHRASE that names a terminology is captured with that name.
    let tree = build("dt_coded_text_c_code_phrase.opt");
    let mut coded = Vec::new();
    all_by_rm(&tree, "DV_CODED_TEXT", &mut coded);
    assert!(
        coded.iter().any(|n| names(n, "local")),
        "the explicit-local C_CODE_PHRASE names `local`, got {:?}",
        coded
            .iter()
            .map(|n| (&n.rm_type, &n.coded_terminologies))
            .collect::<Vec<_>>()
    );
    // The `category` constraint (code_list=[433]) names `openehr`.
    assert!(
        coded.iter().any(|n| names(n, "openehr")),
        "the category C_CODE_PHRASE names `openehr`"
    );
}

#[test]
fn constraint_ref_captures_no_leaf_constraint() {
    // An unbound CONSTRAINT_REF captures no leaf constraint.
    let tree = build("dt_coded_text_constraint_ref.opt");
    let mut coded = Vec::new();
    all_by_rm(&tree, "DV_CODED_TEXT", &mut coded);
    // The content value node behind the CONSTRAINT_REF names no terminology and
    // carries no enumerated code input list.
    assert!(
        coded.iter().all(|n| !names(n, "local")),
        "an unbound CONSTRAINT_REF must not be captured as a local closed list"
    );
}
