// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The language and binding filters of a profiled OPT
//! (`docs/specs/openehr/AM/docs/OPT2/master04-opt_profiled.adoc`).

use openehr_am::v2_4::aom2::archetype::operational_template::OperationalTemplate;
use openehr_am::v2_4::aom2::terminology::archetype_terminology::ArchetypeTerminology;
use openehr_base::language::same_language;

use super::{BindingFilter, OptError};

/// Keep only the listed languages across the OPT's language / terminology /
/// description sections (master04 §Language Filtering). At least one language
/// must remain.
pub(super) fn filter_languages(
    opt: &mut OperationalTemplate,
    keep: &[String],
) -> Result<(), OptError> {
    let kept = |language: &str| keep.iter().any(|named| same_language(named, language));

    // The resulting language set must be non-empty.
    let defined = opt.terminology.term_definitions.keys().any(|l| kept(l));
    if !defined && !kept(&opt.original_language.code_string) {
        return Err(OptError::NoLanguagesLeft);
    }

    let retain = |term: &mut ArchetypeTerminology| {
        term.term_definitions.retain(|language, _| kept(language));
    };
    retain(&mut opt.terminology);
    if let Some(components) = opt.component_terminologies.as_mut() {
        for term in components.values_mut() {
            retain(term);
        }
    }
    if let Some(translations) = opt.translations.as_mut() {
        translations.retain(|language, _| kept(language));
    }
    if let Some(description) = opt.description.as_mut()
        && let Some(details) = description.details.as_mut()
    {
        details.retain(|language, _| kept(language));
    }
    Ok(())
}

/// Remove terminology bindings per `filter` (master04 §Terminology Binding
/// Filtering).
pub(super) fn filter_bindings(term: &mut ArchetypeTerminology, filter: &BindingFilter) {
    match filter {
        BindingFilter::KeepAll => {}
        BindingFilter::RemoveAll => term.term_bindings = None,
        BindingFilter::Remove(terminologies) => {
            if let Some(bindings) = term.term_bindings.as_mut() {
                for t in terminologies {
                    bindings.remove(t);
                }
                if bindings.is_empty() {
                    term.term_bindings = None;
                }
            }
        }
    }
}
