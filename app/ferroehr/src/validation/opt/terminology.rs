// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Terminology-side artefact validity for the OPT 1.4 pass: the codes,
//! bindings and language-consistency rules of the AOM2 terminology package.
//!
//! Rules enforced (`AOM2/master07-terminology_package.adoc`,
//! `AOM2/master08-validation.adoc`):
//! - **VATID** — every at-code used as a `node_id` in the definition is
//!   defined in terminology (master08 line 56).
//! - **VTTBK** — every term-binding key is a defined archetype term, or a path
//!   that names a node of the template (master07 line 77).
//! - **VTCBK** — every constraint-binding key is a defined ac-code
//!   (master07 line 80).
//! - **VTLC** — all term/constraint codes exist in all languages
//!   (master07 line 74).

use std::collections::{BTreeSet, HashSet};

use openehr_its::opt14::types::{
    CArchetypeRoot, CAttribute, CObject, Codedefinitionset, FlatArchetypeOntology,
    OperationalTemplate,
};
use openehr_rm::v1_2::paths::archetype_node_id_is_term_code;

use super::{NodeView, RuleViolation, attribute_children, flat_path};

// ─── VATID (node-id codes defined in terminology) ───────────────────────────────

/// VATID: "check that all codes mentioned in `definition` are defined in
/// terminology" (`AOM2/master08-validation.adoc` line 56), applied to at-code
/// `node_id`s (AOM14/04 §`Node_id`).
///
/// A term code is what the RM path layer reads as one
/// ([`archetype_node_id_is_term_code`]); an empty `node_id`, an archetype id
/// or free text is exempt. The defined codes are collected across the whole
/// flattened OPT, which catches a code defined nowhere and never refuses a
/// correctly scoped one.
pub(super) fn check_node_id(
    node_id: &str,
    defined_at: &HashSet<String>,
) -> Result<(), RuleViolation> {
    if !archetype_node_id_is_term_code(node_id) {
        // A node id CARRYING the at/id leader but failing the code-body grammar
        // (`at0abc`) is a malformed CLAIMED code, not free text: AOM2's own
        // predicate is leader-based (`adl_code_definitions.adoc` §is_at_code),
        // so the string claims code-hood and its body must then satisfy the code
        // syntax.
        let claims_code_leader = (node_id.starts_with("at") || node_id.starts_with("id"))
            && node_id.len() > 2
            && !openehr_rm::v1_2::paths::is_archetype_root_node_id(node_id);
        if claims_code_leader {
            return Err(RuleViolation::new(
                "VATID",
                format!(
                    "node_id '{node_id}' carries the at/id code leader but is not a \
                     well-formed archetype local code (leader + '.'-separated numeric \
                     segments) — a malformed claimed code, not free text"
                ),
            ));
        }
        return Ok(());
    }
    if !defined_at.contains(node_id) {
        return Err(RuleViolation::new(
            "VATID",
            format!("node_id '{node_id}' is used in the definition but not defined in terminology"),
        ));
    }
    Ok(())
}

// ─── VTTBK / VTCBK (binding key validity) ───────────────────────────────────────

/// VTTBK: each term binding key is a defined term or a path of the template.
///
/// "Every term binding must be to either a defined archetype term ('at-code') or
/// to a path that is valid in the flat archetype."
/// (`AOM2/master07-terminology_package.adoc` line 77.) Each key is reported once
/// per terminology, with the binding it stands in.
///
/// An `ac` code as a key is not judged here: it is neither of the two, and
/// constraint bindings have a rule of their own ([`check_constraint_bindings`]).
pub(super) fn check_term_bindings(
    opt: &OperationalTemplate,
    defined_at: &HashSet<String>,
) -> Vec<RuleViolation> {
    let nested = nested_roots(opt);
    let sets = opt
        .definition
        .term_bindings
        .iter()
        .chain(
            flat_ontologies(opt)
                .into_iter()
                .flat_map(|onto| &onto.term_bindings),
        )
        .chain(nested.iter().flat_map(|root| &root.term_bindings));
    let unknown: BTreeSet<(&str, &str)> = sets
        .flat_map(|set| {
            set.items
                .iter()
                .map(|item| (set.terminology.as_str(), item.code.as_str()))
        })
        .filter(|(_, key)| {
            if key.starts_with('/') {
                let mut roots = vec![&opt.definition];
                roots.extend(&nested);
                !flat_path::names_a_node(key, &roots)
            } else {
                archetype_node_id_is_term_code(key) && !defined_at.contains(*key)
            }
        })
        .collect();
    unknown
        .into_iter()
        .map(|(terminology, key)| {
            let what = if key.starts_with('/') {
                "names no node of the template"
            } else {
                "is not defined in its terminology"
            };
            RuleViolation::new(
                "VTTBK",
                format!("the key '{key}' of a term binding to '{terminology}' {what}"),
            )
        })
        .collect()
}

/// VTCBK: "terminology constraint binding key valid. Every constraint binding
/// must be to a defined archetype constraint code ('ac-code')."
/// (`AOM2/master07-terminology_package.adoc` line 80.)
pub(super) fn check_constraint_bindings(
    opt: &OperationalTemplate,
    defined_ac: &HashSet<String>,
) -> Result<(), RuleViolation> {
    for onto in flat_ontologies(opt) {
        for set in &onto.constraint_bindings {
            for item in &set.items {
                if !defined_ac.contains(&item.code) {
                    return Err(RuleViolation::new(
                        "VTCBK",
                        format!(
                            "constraint binding key '{}' is not a defined archetype constraint \
                             code (ac-code)",
                            item.code
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

// ─── VTLC (language consistency) ────────────────────────────────────────────────

/// VTLC: "language consistency. Languages consistent: all term codes and
/// constraint codes exist in all languages."
/// (`AOM2/master07-terminology_package.adoc` line 74.) Applied to each
/// `FlatArchetypeOntology` whose `term_definitions` / `constraint_definitions`
/// are grouped per language: every language must define the same code set.
///
/// NOTE: the per-`C_ARCHETYPE_ROOT` `term_definitions` (a flat
/// `Vec<ARCHETYPE_TERM>`, single-language) carry no language grouping, so VTLC
/// is inert for a single-language OPT — the multi-language code sets live only
/// in `ontology` / `component_ontologies`.
pub(super) fn check_language_consistency(opt: &OperationalTemplate) -> Result<(), RuleViolation> {
    for onto in flat_ontologies(opt) {
        language_consistent(&codes_by_language(&onto.term_definitions), "term")?;
        language_consistent(
            &codes_by_language(&onto.constraint_definitions),
            "constraint",
        )?;
    }
    Ok(())
}

fn codes_by_language(sets: &[Codedefinitionset]) -> Vec<(String, HashSet<String>)> {
    sets.iter()
        .map(|s| {
            (
                s.language.clone(),
                s.items.iter().map(|t| t.code.clone()).collect(),
            )
        })
        .collect()
}

fn language_consistent(
    by_lang: &[(String, HashSet<String>)],
    kind: &str,
) -> Result<(), RuleViolation> {
    if by_lang.len() < 2 {
        return Ok(());
    }
    let Some((ref_lang, ref_codes)) = by_lang.first() else {
        return Ok(());
    };
    for (lang, codes) in by_lang.iter().skip(1) {
        if codes != ref_codes {
            let missing: Vec<&str> = ref_codes
                .symmetric_difference(codes)
                .map(String::as_str)
                .collect();
            return Err(RuleViolation::new(
                "VTLC",
                format!(
                    "the {kind} code set differs between languages '{ref_lang}' and '{lang}' \
                     (e.g. {missing:?}); all codes must exist in all languages"
                ),
            ));
        }
    }
    Ok(())
}

// ─── code collection + ontology / nested-root accessors ─────────────────────────

/// Every archetype term (`at`/`id`) code defined anywhere in the flattened OPT.
pub(super) fn collect_defined_at_codes(opt: &OperationalTemplate) -> HashSet<String> {
    let mut out = HashSet::new();
    out.extend(
        opt.definition
            .term_definitions
            .iter()
            .map(|t| t.code.clone()),
    );
    for root in nested_roots(opt) {
        out.extend(root.term_definitions.iter().map(|t| t.code.clone()));
    }
    for onto in flat_ontologies(opt) {
        for set in &onto.term_definitions {
            out.extend(set.items.iter().map(|t| t.code.clone()));
        }
    }
    out
}

/// Every archetype constraint (`ac`) code defined in the flattened OPT.
pub(super) fn collect_defined_ac_codes(opt: &OperationalTemplate) -> HashSet<String> {
    let mut out = HashSet::new();
    for onto in flat_ontologies(opt) {
        for set in &onto.constraint_definitions {
            out.extend(set.items.iter().map(|t| t.code.clone()));
        }
    }
    out
}

/// `ontology` + every `component_ontologies` entry.
pub(super) fn flat_ontologies(opt: &OperationalTemplate) -> Vec<&FlatArchetypeOntology> {
    opt.ontology
        .iter()
        .chain(opt.component_ontologies.iter())
        .collect()
}

/// Every nested `C_ARCHETYPE_ROOT` under the definition (the flattened slot
/// fillers), excluding the root definition itself.
fn nested_roots(opt: &OperationalTemplate) -> Vec<&CArchetypeRoot> {
    let mut out = Vec::new();
    for attr in &opt.definition.attributes {
        collect_roots_in_attr(attr, &mut out);
    }
    out
}

fn collect_roots_in_attr<'a>(attr: &'a CAttribute, out: &mut Vec<&'a CArchetypeRoot>) {
    for child in attribute_children(attr) {
        if let CObject::CArchetypeRoot(root) = child {
            out.push(root);
            for a in &root.attributes {
                collect_roots_in_attr(a, out);
            }
        } else {
            for a in NodeView::of(child).attributes {
                collect_roots_in_attr(a, out);
            }
        }
    }
}
