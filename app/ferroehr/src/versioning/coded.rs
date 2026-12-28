// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The openEHR code a caller states for `change_type` or `lifecycle_state`.
//!
//! Both are a `DV_CODED_TEXT` of the openEHR terminology (RM common
//! `AUDIT_DETAILS.Change_type_valid`, `VERSION.Lifecycle_state_valid`), and a
//! version keeps the code and the text stated beside it. So a statement neither
//! holds is refused: another terminology, a rubric in the place of the code, or any
//! other attribute of the `DV_CODED_TEXT`, such as a `language` or a mapping.
//!
//! NOTE: RM `data_types` `DV_CODED_TEXT` makes `value` the rubric of its code, so a
//! text that is the rubric of another code of the group contradicts the code and is
//! refused (#8302 names the published CNF data that does so). Any other text, such as
//! a translation openEHR does not publish, is kept and served as it was stated
//! ([`Coded::text`]).

use openehr_rm::prelude::DvCodedText;
use openehr_term::bundle::openehr;

use crate::error::{ServiceError, Violation};
use crate::versioning::audit::{OPENEHR, openehr_coded_text};

/// The languages the openEHR terminology is published in.
const LANGUAGES: [&str; 5] = ["en", "es", "ja", "pt", "zh"];

/// A coded attribute of a version or its audit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Coded {
    /// The openEHR terminology group its code is of.
    pub(crate) group: &'static str,
    /// The attribute, as a refusal names it.
    pub(crate) path: &'static str,
    /// The RM invariant that holds it to its group.
    pub(crate) invariant: &'static str,
}

/// `AUDIT_DETAILS.change_type`.
pub(crate) const CHANGE_TYPE: Coded = Coded {
    group: "audit_change_type",
    path: "change_type",
    invariant: "AUDIT_DETAILS.Change_type_valid",
};

/// `ORIGINAL_VERSION.lifecycle_state`.
pub(crate) const LIFECYCLE_STATE: Coded = Coded {
    group: "version_lifecycle_state",
    path: "lifecycle_state",
    invariant: "ORIGINAL_VERSION.Lifecycle_state_valid",
};

impl Coded {
    /// The code `stated` states.
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] for a code of another terminology, one that
    /// states an attribute a version does not keep ([`unkept`]), one whose text is
    /// empty or cannot stand beside it ([`Self::contradiction`]), and the refusal
    /// of [`Self::member`].
    pub(crate) fn code(self, stated: &DvCodedText) -> Result<&str, ServiceError> {
        let terminology = stated.defining_code.terminology_id.name();
        if terminology != OPENEHR {
            return Err(self.refusal(format!(
                "is coded from {terminology:?}, and only the {OPENEHR} terminology codes it"
            )));
        }
        if let Some(attribute) = unkept(stated) {
            return Err(self.refusal(format!(
                "states {attribute}, which a version does not keep beside the code and its text"
            )));
        }
        if stated.value.is_empty() {
            return Err(
                self.refusal("has an empty value, which breaks DV_TEXT.Valid_value".to_owned())
            );
        }
        let code = self.member(&stated.defining_code.code_string)?;
        match self.contradiction(code, &stated.value) {
            Some(why) => Err(self.refusal(why)),
            None => Ok(code),
        }
    }

    /// Why `text` cannot stand beside `code`: it holds a control character, or it
    /// is the rubric openEHR gives another code of the group, in any language and
    /// case, and not one of `code`.
    pub(crate) fn contradiction(self, code: &str, text: &str) -> Option<String> {
        // The rubric as openEHR writes it is what almost every caller sends.
        let written = |language: &&str| openehr().rubric(self.group, code, language) == Some(text);
        if LANGUAGES.iter().any(written) {
            return None;
        }
        // NOTE: RM `data_types` DV_TEXT holds "legal characters" and does not list them. No
        // rubric has a control character, PostgreSQL stores no NUL, and XML 1.0 §2.2 writes
        // few of the others: our own design.
        if text.chars().any(char::is_control) {
            return Some(format!(
                "states the code {code:?} with a text that holds a control character"
            ));
        }
        let text = text.to_lowercase();
        let named = |code: &str| {
            LANGUAGES.iter().any(|language| {
                openehr()
                    .rubric(self.group, code, language)
                    .is_some_and(|rubric| rubric.to_lowercase() == text)
            })
        };
        if named(code) {
            return None;
        }
        let other = openehr()
            .concepts_in_group(self.group)
            .iter()
            .find(|concept| named(&concept.id))?;
        Some(format!(
            "states the code {code:?} with the text {text:?}, which openEHR gives the code {:?}",
            other.id
        ))
    }

    /// The text to keep beside `code`: the `stated` one, `None` where it is openEHR's
    /// English rubric, which [`Self::served`] gives back, or empty, which states none
    /// (RM `data_types` `DV_TEXT.Valid_value`).
    pub(crate) fn text(self, code: &str, stated: &str) -> Option<String> {
        let kept = !stated.is_empty() && openehr().rubric(self.group, code, "en") != Some(stated);
        kept.then(|| stated.to_owned())
    }

    /// The `DV_CODED_TEXT` of `code`: with the `text` kept beside it, else openEHR's
    /// English rubric.
    pub(crate) fn served(self, code: &str, text: Option<&str>) -> DvCodedText {
        let rubric = || openehr().rubric(self.group, code, "en").unwrap_or(code);
        openehr_coded_text(code, text.unwrap_or_else(rubric).to_owned())
    }

    /// `code`, once it is a code of the group.
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] for anything else, a rubric of the group
    /// included.
    pub(crate) fn member(self, code: &str) -> Result<&str, ServiceError> {
        if openehr().is_valid_code(self.group, code) {
            return Ok(code);
        }
        Err(self.refusal(format!(
            "{code:?} is not a code in the openEHR {} group",
            self.group
        )))
    }

    /// The refusal of a statement that does what `why` says.
    fn refusal(self, why: String) -> ServiceError {
        ServiceError::content_invalid(
            Violation::new(why)
                .with_path(self.path)
                .with_invariant(self.invariant),
        )
    }
}

/// The first attribute `stated` holds beside its code and its text.
///
/// NOTE: RM `data_types` `DV_TEXT` and `CODE_PHRASE` admit these, and no openEHR text says
/// where a version keeps them for a code of its own terminology. Our own design refuses
/// each by name, since the version would be served without it (#8567).
fn unkept(stated: &DvCodedText) -> Option<&'static str> {
    [
        (stated.mappings.is_some(), "mappings"),
        (stated.language.is_some(), "a language"),
        (stated.encoding.is_some(), "an encoding"),
        (stated.formatting.is_some(), "a formatting"),
        (stated.hyperlink.is_some(), "a hyperlink"),
        (
            stated.defining_code.preferred_term.is_some(),
            "a defining_code.preferred_term",
        ),
    ]
    .into_iter()
    .find_map(|(held, attribute)| held.then_some(attribute))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openehr_base::containers::NonEmptyVec;
    use openehr_rm::prelude::TermMapping;

    fn refused(coded: Coded, stated: &DvCodedText) -> bool {
        matches!(
            coded.code(stated),
            Err(ServiceError::Unprocessable { violation, .. })
                if violation.invariant() == Some(coded.invariant)
        )
    }

    #[test]
    fn a_code_of_the_group_is_read_whatever_its_rubric() {
        for rubric in ["creation", "criação", "Creation", "aanmaak"] {
            let stated = openehr_coded_text("249", rubric.to_owned());
            assert_eq!(CHANGE_TYPE.code(&stated).expect("a code"), "249");
        }
        let draft = openehr_coded_text("553", "incomplete".to_owned());
        assert_eq!(LIFECYCLE_STATE.code(&draft).expect("a code"), "553");
    }

    #[test]
    fn a_text_is_kept_where_it_is_not_the_english_rubric() {
        for stated in ["aanmaak", "criação", "Creation", " creation"] {
            let kept = CHANGE_TYPE.text("249", stated);
            assert_eq!(kept.as_deref(), Some(stated));
            assert_eq!(CHANGE_TYPE.served("249", kept.as_deref()).value, stated);
        }
        for (coded, code, stated) in [
            (CHANGE_TYPE, "249", "creation"),
            (CHANGE_TYPE, "249", ""),
            (LIFECYCLE_STATE, "532", "complete"),
        ] {
            assert_eq!(coded.text(code, stated), None, "{code} {stated:?}");
        }
        assert_eq!(LIFECYCLE_STATE.served("532", None).value, "complete");
    }

    #[test]
    fn a_text_that_names_another_code_is_refused_with_both() {
        for (coded, code, text, other) in [
            (CHANGE_TYPE, "249", "modification", "251"),
            (CHANGE_TYPE, "249", "Modification", "251"),
            (CHANGE_TYPE, "251", "criação", "249"),
            (CHANGE_TYPE, "523", "创建", "249"),
            (LIFECYCLE_STATE, "532", "incomplete", "553"),
        ] {
            let stated = openehr_coded_text(code, text.to_owned());
            assert!(refused(coded, &stated), "{code} {text}");
            let why = coded.contradiction(code, text).expect("a contradiction");
            assert!(why.contains(code) && why.contains(other), "{why}");
        }
    }

    #[test]
    fn a_text_with_a_control_character_is_refused() {
        for (coded, code) in [(CHANGE_TYPE, "249"), (LIFECYCLE_STATE, "532")] {
            for text in ["aan\0maak", "aan\u{1}maak", "aan\tmaak", "aanmaak\n"] {
                let stated = openehr_coded_text(code, text.to_owned());
                assert!(refused(coded, &stated), "{code} {text:?}");
            }
        }
    }

    #[test]
    fn every_language_openehr_publishes_is_read() {
        let assets = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/openehr-term/assets"
        );
        let mut published: Vec<String> = std::fs::read_dir(assets)
            .expect("the terminology assets")
            .map(|entry| entry.expect("an asset").path())
            .filter(|path| path.join("openehr_terminology.xml").is_file())
            .filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()))
            .collect();
        published.sort_unstable();
        assert_eq!(published, LANGUAGES);
        for language in LANGUAGES {
            for coded in [CHANGE_TYPE, LIFECYCLE_STATE] {
                assert!(
                    openehr().rubric(coded.group, "523", language).is_some(),
                    "{} in {language}",
                    coded.group
                );
            }
        }
    }

    #[test]
    fn a_code_of_another_terminology_is_refused() {
        let mut stated = openehr_coded_text("249", "creation".to_owned());
        "SNOMED-CT".clone_into(&mut stated.defining_code.terminology_id.value);
        assert!(refused(CHANGE_TYPE, &stated));
        "local".clone_into(&mut stated.defining_code.terminology_id.value);
        assert!(refused(LIFECYCLE_STATE, &stated));
    }

    #[test]
    fn a_rubric_or_a_code_of_another_group_is_refused() {
        for (coded, code) in [
            (CHANGE_TYPE, "creation"),
            (CHANGE_TYPE, "532"),
            (CHANGE_TYPE, ""),
            (LIFECYCLE_STATE, "complete"),
            (LIFECYCLE_STATE, "249"),
        ] {
            let stated = openehr_coded_text(code, String::from("a rubric"));
            assert!(refused(coded, &stated), "{} {code:?}", coded.path);
        }
    }

    /// Each attribute a version would be served without is refused by its name.
    #[test]
    fn an_attribute_no_version_keeps_is_refused_by_name() {
        let plain = || {
            serde_json::json!({
                "_type": "DV_CODED_TEXT",
                "value": "aanmaak",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": "249"
                }
            })
        };
        let read = |value: &serde_json::Value| {
            openehr_its::json::from_canonical_value::<DvCodedText>(value).expect("a coded text")
        };
        assert_eq!(CHANGE_TYPE.code(&read(&plain())).expect("a code"), "249");
        let code = |terminology: &str, code: &str| {
            serde_json::json!({
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
                "code_string": code
            })
        };
        for (attribute, value) in [
            ("language", code("ISO_639-1", "nl")),
            ("encoding", code("IANA_character-sets", "UTF-8")),
            ("formatting", serde_json::json!("plain")),
            (
                "hyperlink",
                serde_json::json!({ "_type": "DV_URI", "value": "https://example.org/249" }),
            ),
            ("preferred_term", serde_json::json!("creation")),
        ] {
            let mut stated = plain();
            let holder = if attribute == "preferred_term" {
                &mut stated["defining_code"]
            } else {
                &mut stated
            };
            holder[attribute] = value;
            match CHANGE_TYPE.code(&read(&stated)) {
                Err(ServiceError::Unprocessable { violation, .. }) => assert!(
                    violation.to_string().contains(attribute),
                    "{attribute}: {violation}"
                ),
                other => panic!("{attribute} must be refused, got {other:?}"),
            }
        }
    }

    #[test]
    fn an_empty_text_beside_a_code_is_refused() {
        for (coded, code) in [(CHANGE_TYPE, "249"), (LIFECYCLE_STATE, "532")] {
            assert!(refused(coded, &openehr_coded_text(code, String::new())));
        }
    }

    #[test]
    fn a_mapped_code_is_refused() {
        let mut stated = openehr_coded_text("249", "creation".to_owned());
        stated.mappings = Some(NonEmptyVec::of(TermMapping {
            r#match: '=',
            purpose: None,
            target: stated.defining_code.clone(),
        }));
        assert!(refused(CHANGE_TYPE, &stated));
    }
}
