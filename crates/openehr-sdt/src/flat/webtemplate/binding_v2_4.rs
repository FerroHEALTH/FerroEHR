// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The external terms the `v2_4` Web Template front end
//! ([`super::builder_v2_4`]) writes for a coded constraint whose at-codes the
//! template binds to a terminology.
//!
//! An operational template may write the target of a term binding in data in
//! place of the archetype's own at-code (ADL2
//! `master08-terminology_integration.adoc` §"From Constraints to Concrete
//! Codes in Data"; the `[atN@ttttt]` and `[acN@ttttt]` form of ADL2
//! `master04.5-cadl_primitive_types.adoc`), the substitution AOM2
//! `master04.2-constraint_model-semantics.adoc` §"Terminology Code
//! Resolution" names `value_set_substituted`. A binding target is a URI in the
//! IHTSDO form (AOM2 `master01-preface.adoc`), `http://openehr.org/id/433` for
//! the openEHR term `433`.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use openehr_am::v2_4::aom2::terminology::archetype_terminology::ArchetypeTerminology;
use openehr_base::language::in_language;

use super::model::WebTemplateBindingCodedValue;
use crate::flat::room::Room;

/// The terminology an `@ttttt` operational binding names on a constraint,
/// split from the constraint's code: `ac1@snomed_ct` reads as `ac1` and
/// `snomed_ct`.
pub(super) fn split_operational(constraint: &str) -> (&str, Option<&str>) {
    match constraint.split_once('@') {
        Some((code, terminology)) => (code.trim(), Some(terminology.trim())),
        None => (constraint.trim(), None),
    }
}

/// The admitted at-codes written as their bound terms, or `None` to keep the
/// local codes when a code is unbound (AOM2 `master04.2` §"Terminology Code
/// Resolution"). An `@ttttt` binding's terminology wins, then the one that binds
/// every code, then `openehr`.
pub(super) fn bound_codes<'t>(
    term: &'t ArchetypeTerminology,
    operational: Option<&str>,
    codes: &[String],
) -> Option<(&'t str, Vec<String>)> {
    if codes.is_empty() {
        return None;
    }
    let bindings = term.term_bindings.as_ref()?;
    let covering = |targets: &BTreeMap<String, String>| -> Option<Vec<String>> {
        codes
            .iter()
            .map(|code| targets.get(code).and_then(|uri| bound_term_code(uri)))
            .collect()
    };
    if let Some(named) = operational {
        let (terminology, targets) = bindings
            .iter()
            .find(|(terminology, _)| terminology.eq_ignore_ascii_case(named))?;
        return covering(targets).map(|bound| (terminology.as_str(), bound));
    }
    let mut full: Vec<(&str, Vec<String>)> = bindings
        .iter()
        .filter_map(|(terminology, targets)| {
            covering(targets).map(|bound| (terminology.as_str(), bound))
        })
        .collect();
    if full.len() == 1 {
        return full.pop();
    }
    // NOTE: AOM2 master04.2 §"Terminology Code Resolution" names no winner among
    // several full bindings; preferring `openehr` is our own design.
    full.into_iter()
        .find(|(terminology, _)| terminology.eq_ignore_ascii_case("openehr"))
}

/// The code a term-binding URI names, the segment after `/id/`; `None` for
/// another form.
fn bound_term_code(uri: &str) -> Option<String> {
    let (_, code) = uri.trim().rsplit_once("/id/")?;
    (!code.is_empty() && !code.contains('/')).then(|| code.to_owned())
}

/// The external term bindings for `code` in `term` (master04 §"Web Template
/// Metadata": `termBindings`).
pub(super) fn term_bindings_of(
    term: &ArchetypeTerminology,
    code: &str,
    room: &Room,
) -> IndexMap<String, WebTemplateBindingCodedValue> {
    let mut out = IndexMap::new();
    if code.is_empty() {
        return out;
    }
    let Some(bindings) = &term.term_bindings else {
        return out;
    };
    for (terminology, map) in bindings {
        if let Some(uri) = map.get(code)
            && !uri.trim().is_empty()
            && room.take(terminology.len() + uri.len())
        {
            out.insert(
                terminology.clone(),
                WebTemplateBindingCodedValue {
                    value: uri.clone(),
                    terminology_id: terminology.clone(),
                },
            );
        }
    }
    out
}

/// The `text` rubric for `code` in `term` at `lang`.
pub(super) fn rubric_text(term: &ArchetypeTerminology, code: &str, lang: &str) -> Option<String> {
    in_language(&term.term_definitions, lang)?
        .get(code)
        .map(|t| t.text.clone())
        .filter(|s| !s.is_empty())
}

/// The bytes of every term `term` defines in `language`.
pub(super) fn length_of_terms(term: &ArchetypeTerminology, language: &str) -> usize {
    let terms = in_language(&term.term_definitions, language);
    terms
        .into_iter()
        .flatten()
        .map(|(code, term)| code.len() + term.text.len() + term.description.len())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminology(bindings: &[(&str, &[(&str, &str)])]) -> ArchetypeTerminology {
        ArchetypeTerminology {
            is_differential: false,
            original_language: "en".to_owned(),
            concept_code: "id1".to_owned(),
            term_definitions: BTreeMap::new(),
            value_sets: None,
            terminology_extracts: None,
            term_bindings: Some(
                bindings
                    .iter()
                    .map(|(name, targets)| {
                        let targets = targets
                            .iter()
                            .map(|(code, uri)| ((*code).to_owned(), (*uri).to_owned()))
                            .collect();
                        ((*name).to_owned(), targets)
                    })
                    .collect(),
            ),
        }
    }

    fn codes(list: &[&str]) -> Vec<String> {
        list.iter().map(|c| (*c).to_owned()).collect()
    }

    #[test]
    fn an_openehr_binding_names_its_term() {
        let term = terminology(&[("openehr", &[("at1", "http://openehr.org/id/433")])]);
        assert_eq!(
            bound_codes(&term, None, &codes(&["at1"])),
            Some(("openehr", codes(&["433"])))
        );
    }

    #[test]
    fn a_partial_binding_keeps_the_local_codes() {
        let term = terminology(&[("snomed_ct", &[("at1", "http://snomed.info/id/1")])]);
        assert_eq!(bound_codes(&term, None, &codes(&["at1", "at2"])), None);
    }

    #[test]
    fn openehr_wins_among_several_full_bindings_and_an_operational_one_wins_over_both() {
        let term = terminology(&[
            ("openehr", &[("at1", "http://openehr.org/id/433")]),
            ("snomed_ct", &[("at1", "http://snomed.info/id/7")]),
        ]);
        let at1 = codes(&["at1"]);
        assert_eq!(
            bound_codes(&term, None, &at1),
            Some(("openehr", codes(&["433"])))
        );
        assert_eq!(
            bound_codes(&term, Some("snomed_ct"), &at1),
            Some(("snomed_ct", codes(&["7"])))
        );
        assert_eq!(bound_codes(&term, Some("loinc"), &at1), None);
    }

    #[test]
    fn a_uri_without_an_id_segment_names_no_term() {
        assert_eq!(
            bound_term_code("http://snomed.info/id/406464007"),
            Some("406464007".to_owned())
        );
        assert_eq!(bound_term_code("http://example.org/valueset/12"), None);
        assert_eq!(bound_term_code("http://example.org/id/"), None);
    }

    #[test]
    fn an_operational_binding_splits_from_its_code() {
        assert_eq!(
            split_operational("ac1@snomed_ct"),
            ("ac1", Some("snomed_ct"))
        );
        assert_eq!(split_operational("at3"), ("at3", None));
    }
}
