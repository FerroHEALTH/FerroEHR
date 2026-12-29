// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The flat form holds "those languages available in both the flat parent [...]
//! and the new specialisation" (ADL2 `master09.07-spec_languages.adoc`), so an
//! operational template defines each of its codes in each of its languages
//! (AOM2 `master07-terminology_package.adoc` VTLC).

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_adl::print::print;
use openehr_adl::validate::bindings::NoTerminologyResolver;
use openehr_adl::validate::catalogue::Severity;
use openehr_adl::validate::rm::ProductionRmModel;
use openehr_adl::validate::validate_source;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_am::v2_4::aom2::archetype::operational_template::OperationalTemplate;
use openehr_am::v2_4::aom2::terminology::archetype_terminology::ArchetypeTerminology;

/// The languages of the two archetypes a template is written over.
const PUBLISHED: [&str; 3] = ["en", "nl", "pt-br"];

/// A `terminology` section defining `codes` in each of `languages`.
fn terminology(languages: &[&str], codes: &[&str]) -> String {
    let in_language = |language: &&str| {
        let terms: Vec<String> = codes
            .iter()
            .map(|code| {
                let (text, about) = (
                    format!("{code} {language}"),
                    format!("{code} in {language}"),
                );
                format!("[\"{code}\"] = <text = <\"{text}\">; description = <\"{about}\">>\n")
            })
            .collect();
        format!("[\"{language}\"] = <\n{}>\n", terms.concat())
    };
    let sections: Vec<String> = languages.iter().map(in_language).collect();
    format!(
        "terminology\n    term_definitions = <\n{}    >\n",
        sections.concat()
    )
}

/// A `language` and `description` section authored in the first of `languages`
/// and translated to the others.
fn authored(languages: &[&str]) -> String {
    let (original, others) = languages.split_first().expect("one language");
    let translated: Vec<String> = others
        .iter()
        .map(|language| {
            format!(
                "        [\"{language}\"] = <\n            language = <[ISO_639-1::{language}]>\n            \
                 author = <\n                [\"name\"] = <\"Synthetic translator\">\n            \
                 >\n        >\n"
            )
        })
        .collect();
    let details: Vec<String> = languages
        .iter()
        .map(|language| {
            format!(
                "        [\"{language}\"] = <\n            language = <[ISO_639-1::{language}]>\n            \
                 purpose = <\"A synthetic part, in {language}.\">\n        >\n"
            )
        })
        .collect();
    let translations = if others.is_empty() {
        String::new()
    } else {
        format!("    translations = <\n{}    >\n", translated.concat())
    };
    format!(
        "language\n    original_language = <[ISO_639-1::{original}]>\n{translations}\n\
         description\n    lifecycle_state = <\"unmanaged\">\n    original_author = <\n        \
         [\"name\"] = <\"Synthetic author\">\n    >\n    details = <\n{}    >\n",
        details.concat()
    )
}

fn section_archetype() -> String {
    format!(
        "archetype (adl_version=2.4.0; rm_release=1.1.0)\n    openEHR-EHR-SECTION.synthetic_part.v1.0.0\n\n\
         {}\ndefinition\n    SECTION[id1]\n\n{}",
        authored(&PUBLISHED),
        terminology(&PUBLISHED, &["id1"])
    )
}

fn composition_archetype() -> String {
    format!(
        "archetype (adl_version=2.4.0; rm_release=1.1.0)\n    openEHR-EHR-COMPOSITION.synthetic_whole.v1.0.0\n\n\
         {}\ndefinition\n    COMPOSITION[id1] matches {{\n        content matches {{\n            \
         allow_archetype SECTION[id2] matches {{\n                include\n                    \
         archetype_id/value matches {{/openEHR-EHR-SECTION\\..*/}}\n            }}\n        }}\n    }}\n\n{}",
        authored(&PUBLISHED),
        terminology(&PUBLISHED, &["id1", "id2"])
    )
}

/// A template over both archetypes, its section an overlay, its own terms in
/// `languages`.
fn template(languages: &[&str]) -> String {
    format!(
        "template (adl_version=2.4.0; rm_release=1.1.0)\n    openEHR-EHR-COMPOSITION.t_synthetic_whole.v1.0.0\n\n\
         specialize\n    openEHR-EHR-COMPOSITION.synthetic_whole.v1\n\n{}\ndefinition\n    \
         COMPOSITION[id1.1] matches {{\n        content matches {{\n            \
         use_archetype SECTION[id2.1, openEHR-EHR-SECTION.t_synthetic_part.v1]\n        }}\n    }}\n\n{}\
         ----------------------------------------------------------------\n\
         template_overlay\n    openEHR-EHR-SECTION.t_synthetic_part.v1.0.0\n\n\
         specialize\n    openEHR-EHR-SECTION.synthetic_part.v1\n\ndefinition\n    SECTION[id1.1]\n\n{}",
        authored(languages),
        terminology(languages, &["id1.1", "id2.1"]),
        terminology(languages, &["id1.1"])
    )
}

fn parse(src: &str) -> Archetype {
    parse_artefact(src, Dialect::Adl2).unwrap_or_else(|e| panic!("it parses: {e:?}\n{src}"))
}

fn sources() -> ArchetypeRepository {
    let mut repo = ArchetypeRepository::default();
    repo.insert(parse(&section_archetype()));
    repo.insert(parse(&composition_archetype()));
    repo
}

fn operational(languages: &[&str]) -> OperationalTemplate {
    create_opt(&parse(&template(languages)), &sources())
        .unwrap_or_else(|e| panic!("the operational template: {e}"))
        .template
}

fn languages_of(terminology: &ArchetypeTerminology) -> Vec<&str> {
    terminology
        .term_definitions
        .keys()
        .map(String::as_str)
        .collect()
}

/// The languages of the root's terminology, then of each constituent's.
fn every_language(opt: &OperationalTemplate) -> Vec<Vec<&str>> {
    let components = opt.component_terminologies.iter().flatten();
    std::iter::once(&opt.terminology)
        .chain(components.map(|(_, terminology)| terminology))
        .map(languages_of)
        .collect()
}

/// The errors of `opt` after a print and a read back, over the archetypes it
/// was made of.
fn errors(opt: OperationalTemplate) -> Vec<String> {
    let printed = print(&Archetype::AuthoredArchetype(Box::new(
        AuthoredArchetype::OperationalTemplate(Box::new(opt)),
    )))
    .expect("it prints");
    validate_source(
        &printed,
        Some(&sources()),
        &ProductionRmModel,
        &NoTerminologyResolver,
    )
    .unwrap_or_else(|e| panic!("it reads back: {e:?}\n{printed}"))
    .into_iter()
    .filter(|issue| issue.severity == Severity::Error)
    .map(|issue| format!("{:?}: {}", issue.code, issue.message))
    .collect()
}

#[test]
fn a_template_in_one_language_over_archetypes_in_three_is_valid() {
    let opt = operational(&["en"]);
    assert_eq!(every_language(&opt), [["en"], ["en"]]);
    let terms = &opt.terminology.term_definitions["en"];
    for code in ["id1", "id2", "id1.1", "id2.1"] {
        assert!(terms.contains_key(code), "{code} keeps its term: {terms:?}");
    }
    assert_eq!(errors(opt), Vec::<String>::new());
}

#[test]
fn a_template_in_two_languages_keeps_both() {
    let opt = operational(&["en", "nl"]);
    assert_eq!(every_language(&opt), [["en", "nl"], ["en", "nl"]]);
    assert_eq!(opt.terminology.term_definitions["nl"]["id1"].text, "id1 nl");
    assert_eq!(errors(opt), Vec::<String>::new());
}

/// "Any new languages introduced in the latter not available in the flat parent
/// will be discarded" (ADL2 §9.07).
#[test]
fn a_language_the_parent_lacks_is_discarded() {
    let opt = operational(&["en", "fi"]);
    assert_eq!(every_language(&opt), [["en"], ["en"]]);
}

/// Tags are case-insensitive (TERM `languages`), so a template in `pt-BR` keeps
/// the terms its archetypes define in `pt-br`, under its own spelling.
#[test]
fn a_language_the_parent_spells_otherwise_is_kept() {
    let opt = operational(&["en", "pt-BR"]);
    assert_eq!(every_language(&opt), [["en", "pt-BR"], ["en", "pt-BR"]]);
    let terms = &opt.terminology.term_definitions["pt-BR"];
    assert_eq!(terms["id1"].text, "id1 pt-br");
    assert_eq!(terms["id1.1"].text, "id1.1 pt-BR");
    assert_eq!(errors(opt), Vec::<String>::new());
}
