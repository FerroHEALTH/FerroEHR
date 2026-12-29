// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Two spellings of one language tag are one language in every rule that
//! compares languages, both ways round, and another tag stays another one.
//!
//! TERM `SupportTerminology/terminology_code_sets_vars.adoc`, `languages`: "Tags
//! are case-insensitive; the conventional form uses an uppercase region subtag".
//! The rules are VOLT (AOM2 `master08-validation.adoc` §Phase 1), VOTM and VOKU
//! (AOM2 `master03-archetype_package.adoc` §Validity Rules) and VRDLA, our own.

#![allow(
    clippy::panic,
    reason = "test assertions panic by design, including in fixture helpers outside #[test] fns"
)]

use openehr_adl::parse::Dialect;
use openehr_adl::validate::catalogue::Severity;
use openehr_adl::validate::validate_source_integrity;

/// An archetype whose original language is `original`, translated under the key
/// `translation` whose block names `declared`, with terms under `terms`.
fn archetype(original: &str, translation: (&str, &str), terms: &[&str]) -> String {
    let (key, declared) = translation;
    let defined: Vec<String> = terms
        .iter()
        .map(|tag| {
            format!(
                "        [\"{tag}\"] = <\n            [\"id1\"] = <text = <\"root\">; \
                 description = <\"root\">>\n        >\n"
            )
        })
        .collect();
    let defined = defined.concat();
    format!(
        "archetype (adl_version=2.4.0; rm_release=1.1.0)\n    openEHR-EHR-SECTION.tags.v1.0.0\n\n\
         language\n    original_language = <[ISO_639-1::{original}]>\n    translations = <\n        \
         [\"{key}\"] = <\n            language = <[ISO_639-1::{declared}]>\n            author = <\n                \
         [\"name\"] = <\"Synthetic translator\">\n            >\n        >\n    >\n\n\
         description\n    lifecycle_state = <\"unmanaged\">\n    original_author = <\n        \
         [\"name\"] = <\"Synthetic author\">\n    >\n    details = <\n        [\"{key}\"] = <\n            \
         language = <[ISO_639-1::{declared}]>\n            purpose = <\"Synthetic.\">\n        >\n    >\n\n\
         definition\n    SECTION[id1]\n\nterminology\n    term_definitions = <\n{defined}    >\n"
    )
}

/// The codes of the errors of `source`, each once and sorted.
fn errors(source: &str) -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = validate_source_integrity(source, Dialect::Adl2, None)
        .unwrap_or_else(|e| panic!("it parses: {e:?}\n{source}"))
        .iter()
        .filter(|issue| issue.severity == Severity::Error)
        .map(|issue| issue.code.mnemonic())
        .collect();
    codes.sort_unstable();
    codes.dedup();
    codes
}

#[test]
fn another_spelling_of_a_tag_is_the_same_language() {
    for (upper, lower) in [("pt-PT", "pt-pt"), ("pt-pt", "pt-PT")] {
        for source in [
            // VOLT: the terms of the original language.
            archetype(upper, ("en", "en"), &[lower, "en"]),
            // VOTM: the terms of a translation; VRDLA: the language its blocks name.
            archetype("en", (upper, lower), &["en", lower]),
        ] {
            assert_eq!(errors(&source), Vec::<&str>::new(), "{source}");
        }
    }
}

#[test]
fn another_tag_is_another_language() {
    let other = archetype("pt-PT", ("en", "en"), &["pt-br", "en"]);
    assert_eq!(errors(&other), ["VOLT"]);
    let named = archetype("en", ("pt-PT", "pt-br"), &["en", "pt-pt"]);
    assert_eq!(errors(&named), ["VRDLA"]);
    let untold = archetype("en", ("pt-PT", "pt-PT"), &["en", "pt-br"]);
    assert_eq!(errors(&untold), ["VOTM"]);
}

/// VOKU: the keys of a list are unique, and two spellings are one key.
#[test]
fn a_language_stands_once_in_a_list_keyed_by_language() {
    let terms = archetype("en", ("pt-PT", "pt-PT"), &["en", "pt-pt", "pt-PT"]);
    assert_eq!(errors(&terms), ["VOKU"]);

    let once = archetype("en", ("pt-PT", "pt-PT"), &["en", "pt-PT"]);
    for (open, close) in [
        ("    translations = <\n", "    >\n\ndescription"),
        ("    details = <\n", "    >\n\ndefinition"),
    ] {
        let (head, rest) = once.split_once(open).expect("the list opens");
        let (block, tail) = rest.split_once(close).expect("the list closes");
        let again = block.replace("pt-PT", "pt-pt");
        let twice = format!("{head}{open}{block}{again}{close}{tail}");
        assert_eq!(errors(&twice), ["VOKU"], "{twice}");
    }

    let noted = |tags: &[&str]| {
        let blocks: Vec<String> = tags
            .iter()
            .map(|tag| {
                format!("        [\"{tag}\"] = <\n            [\"/\"] = <[\"note\"] = <\"synthetic\">>\n        >\n")
            })
            .collect();
        let blocks = blocks.concat();
        format!("{once}\nannotations\n    documentation = <\n{blocks}    >\n")
    };
    assert_eq!(errors(&noted(&["en", "pt-PT"])), Vec::<&str>::new());
    assert_eq!(errors(&noted(&["pt-PT", "pt-pt"])), ["VOKU"]);
}
