// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The openEHR code a caller states for `change_type` or `lifecycle_state`.
//!
//! Both are a `DV_CODED_TEXT` of the openEHR terminology (RM common
//! `AUDIT_DETAILS.Change_type_valid`, `VERSION.Lifecycle_state_valid`), and a
//! version keeps the code and what is stated beside it. So a statement that is no
//! code of the group is refused: another terminology, or a rubric in the place of
//! the code.
//!
//! NOTE: RM `data_types` `DV_CODED_TEXT` makes `value` the rubric of its code, so a
//! text that is the rubric of another code of the group contradicts the code and is
//! refused (#8302 names the published CNF data that does so). Any other text, such as
//! a translation openEHR does not publish, is kept and served as it was stated, and
//! so is every other attribute `DV_TEXT` and `CODE_PHRASE` admit ([`Coded::stated`]).

use openehr_rm::prelude::DvCodedText;
use openehr_term::bundle::openehr;
use serde_json::Value;

use crate::error::{ServiceError, Violation};
use crate::storage::version_repo::stated::Stated;
use crate::versioning::audit::{OPENEHR, openehr_coded_text, refuse_invalid};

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
    /// [`ServiceError::Unprocessable`] for a code of another terminology, one whose
    /// text is empty or cannot stand beside it ([`Self::contradiction`]), one with a character no
    /// version can hold ([`unwritable`]), one with an attribute
    /// that breaks its own invariant (RM `data_types` `DV_TEXT.Language_valid`,
    /// `Encoding_valid`, `Mappings_valid`, `Formatting_valid`), and the refusal of
    /// [`Self::member`].
    pub(crate) fn code(self, stated: &DvCodedText) -> Result<&str, ServiceError> {
        let terminology = stated.defining_code.terminology_id.name();
        if terminology != OPENEHR {
            return Err(self.refusal(format!(
                "is coded from {terminology:?}, and only the {OPENEHR} terminology codes it"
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
            None if says_more(stated) => {
                if let Some(why) = unwritable(stated) {
                    return Err(self.refusal(why));
                }
                refuse_invalid(stated, "DV_CODED_TEXT", self.path)?;
                Ok(code)
            }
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

    /// What to keep of `stated` beside `code`: its text ([`Self::text`]), and the
    /// whole of it where it says more than a code and a text. `None` where
    /// [`Self::served`] gives it back from the code alone.
    pub(crate) fn stated(self, code: &str, stated: &DvCodedText) -> Option<Stated> {
        let whole = says_more(stated).then(|| {
            let mut whole = stated.clone();
            code.clone_into(&mut whole.defining_code.code_string);
            if whole.value.is_empty() {
                self.rubric(code).clone_into(&mut whole.value);
            }
            Box::new(whole)
        });
        let text = self.text(code, &stated.value);
        (text.is_some() || whole.is_some()).then_some(Stated { text, whole })
    }

    /// `stated` as [`Self::stated`] keeps it beside `code`.
    pub(crate) fn kept(self, code: &str, stated: Stated) -> Option<Stated> {
        let text = stated.text.and_then(|text| self.text(code, &text));
        let whole = stated.whole;
        (text.is_some() || whole.is_some()).then_some(Stated { text, whole })
    }

    /// The `DV_CODED_TEXT` of `code`: as it was `stated` where that says more than a
    /// code and a text, else with the text kept beside it or openEHR's English
    /// rubric.
    pub(crate) fn served(self, code: &str, stated: Option<&Stated>) -> DvCodedText {
        if let Some(whole) = stated.and_then(|stated| stated.whole.as_deref()) {
            return whole.clone();
        }
        let text = stated.and_then(|stated| stated.text.as_deref());
        openehr_coded_text(code, text.unwrap_or_else(|| self.rubric(code)).to_owned())
    }

    /// openEHR's English rubric of `code`.
    fn rubric(self, code: &str) -> &str {
        openehr().rubric(self.group, code, "en").unwrap_or(code)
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

/// What the wrapped original states beside the `code` of its lifecycle state: every
/// attribute of it, as RM common master06 §Copying keeps a received version.
///
/// # Errors
/// [`ServiceError::precondition`] when it is not a canonical `DV_CODED_TEXT`, or holds
/// a character no version can hold ([`unwritable`]).
pub(crate) fn received_state(ov: &Value, code: &str) -> Result<Option<Stated>, ServiceError> {
    let Some(stated) = ov.get("lifecycle_state") else {
        return Ok(None);
    };
    if stated.get("defining_code").is_none() {
        let text = stated.get("value").and_then(Value::as_str);
        return Ok(
            text.and_then(|text| LIFECYCLE_STATE.kept(code, Stated::of_text(text.to_owned())))
        );
    }
    let stated = openehr_its::json::from_canonical_value::<DvCodedText>(stated).map_err(|e| {
        ServiceError::precondition(format!(
            "imported ORIGINAL_VERSION.lifecycle_state is not a canonical DV_CODED_TEXT \
             (RM common original_version.adoc §Attributes): {e}"
        ))
    })?;
    if let Some(why) = unwritable(&stated) {
        return Err(ServiceError::precondition(format!(
            "imported ORIGINAL_VERSION.lifecycle_state {why}"
        )));
    }
    Ok(LIFECYCLE_STATE.stated(code, &stated))
}

/// Why a version cannot hold `stated`: one of its strings has a character that
/// XML 1.0 §2.2 does not write, NUL among them, which PostgreSQL does not store
/// either (PostgreSQL 18 §8.14). `None` where it can.
///
/// No openEHR spec says which characters are the "legal characters" of `DV_TEXT`:
/// our own design.
pub(crate) fn unwritable(stated: &DvCodedText) -> Option<String> {
    fn below(at: &mut Vec<String>, value: &Value) -> bool {
        match value {
            Value::String(text) => text.chars().any(|c| {
                matches!(c, '\u{fffe}' | '\u{ffff}') || c < ' ' && !matches!(c, '\t' | '\n' | '\r')
            }),
            Value::Array(items) => items.iter().enumerate().any(|(index, item)| {
                at.push(index.to_string());
                below(at, item) || at.pop().is_none()
            }),
            Value::Object(members) => members.iter().any(|(name, member)| {
                at.push(name.clone());
                below(at, member) || at.pop().is_none()
            }),
            Value::Null | Value::Bool(_) | Value::Number(_) => false,
        }
    }
    let mut at = Vec::new();
    below(&mut at, &openehr_its::json::to_canonical_value(stated)).then(|| {
        format!(
            "holds a character in {} that no XML 1.0 document can carry",
            at.join("/")
        )
    })
}

/// Whether `stated` says more than an openEHR code and a text.
fn says_more(stated: &DvCodedText) -> bool {
    stated.hyperlink.is_some()
        || stated.formatting.is_some()
        || stated.mappings.is_some()
        || stated.language.is_some()
        || stated.encoding.is_some()
        || stated.defining_code.preferred_term.is_some()
        || stated.defining_code.terminology_id.value != OPENEHR
}

#[cfg(test)]
mod tests {
    use super::*;
    use openehr_base::containers::NonEmptyVec;
    use openehr_rm::prelude::{DvUri, DvUriData, TermMapping};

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
            let kept = CHANGE_TYPE.stated("249", &openehr_coded_text("249", stated.to_owned()));
            let kept = kept.expect("a text of its own");
            assert_eq!(kept.text.as_deref(), Some(stated));
            assert_eq!(kept.whole, None);
            assert_eq!(CHANGE_TYPE.served("249", Some(&kept)).value, stated);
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

    /// A `DV_CODED_TEXT` with one attribute more than a code and a text, each.
    fn saying_more() -> Vec<DvCodedText> {
        let plain = openehr_coded_text("249", "aanmaak".to_owned());
        let code = |terminology: &str, code: &str| {
            let mut of = plain.defining_code.clone();
            terminology.clone_into(&mut of.terminology_id.value);
            code.clone_into(&mut of.code_string);
            of
        };
        let with = |set: &dyn Fn(&mut DvCodedText)| {
            let mut stated = plain.clone();
            set(&mut stated);
            stated
        };
        vec![
            with(&|s| s.language = Some(Box::new(code("ISO_639-1", "nl")))),
            with(&|s| s.encoding = Some(Box::new(code("IANA_character-sets", "UTF-8")))),
            with(&|s| s.formatting = Some("plain".to_owned())),
            with(&|s| {
                s.hyperlink = Some(DvUri::DvUri(DvUriData {
                    value: "https://example.org/249".to_owned(),
                }));
            }),
            with(&|s| {
                s.mappings = Some(NonEmptyVec::of(TermMapping {
                    r#match: '=',
                    purpose: None,
                    target: code("SNOMED-CT", "0"),
                }));
            }),
            with(&|s| s.defining_code.preferred_term = Some("creation".to_owned())),
            with(&|s| "openehr(3.1.0)".clone_into(&mut s.defining_code.terminology_id.value)),
        ]
    }

    #[test]
    fn every_attribute_beside_the_text_is_kept_and_served() {
        for stated in saying_more() {
            assert_eq!(CHANGE_TYPE.code(&stated).expect("admitted"), "249");
            let kept = CHANGE_TYPE.stated("249", &stated).expect("kept");
            assert_eq!(kept.text.as_deref(), Some("aanmaak"));
            assert_eq!(CHANGE_TYPE.served("249", Some(&kept)), stated);
            let columns = Stated::columns(Some(&kept)).expect("two columns");
            let [text, whole] = columns.as_slice() else {
                panic!("{columns:?}")
            };
            let read = Stated::of_columns(text.clone(), whole.as_deref()).expect("it reads");
            assert_eq!(read, Some(kept));
        }
    }

    #[test]
    fn an_empty_text_beside_a_code_is_refused() {
        for (coded, code) in [(CHANGE_TYPE, "249"), (LIFECYCLE_STATE, "532")] {
            assert!(refused(coded, &openehr_coded_text(code, String::new())));
        }
    }

    #[test]
    fn a_character_no_version_can_hold_is_refused_wherever_it_stands() {
        for character in ['\0', '\u{1}', '\u{b}', '\u{fffe}'] {
            let bad = format!("a{character}b");
            let mut preferred = openehr_coded_text("249", "aanmaak".to_owned());
            preferred.defining_code.preferred_term = Some(bad.clone());
            let mut target = openehr_coded_text("249", "aanmaak".to_owned());
            let mut code = target.defining_code.clone();
            code.code_string.clone_from(&bad);
            target.mappings = Some(NonEmptyVec::of(TermMapping {
                r#match: '=',
                purpose: None,
                target: code,
            }));
            for (stated, named) in [
                (preferred, "defining_code/preferred_term"),
                (target, "mappings/0/target/code_string"),
            ] {
                assert!(refused(CHANGE_TYPE, &stated), "{character:?} in {named}");
                let why = unwritable(&stated).expect("a refusal");
                assert!(why.contains(named), "{why}");
            }
        }
        let mut lines = openehr_coded_text("249", "aanmaak".to_owned());
        lines.defining_code.preferred_term = Some("one\ttwo\r\nthree".to_owned());
        assert_eq!(CHANGE_TYPE.code(&lines).expect("admitted"), "249");
    }

    #[test]
    fn an_attribute_that_breaks_its_invariant_is_refused() {
        let mut stated = openehr_coded_text("249", "aanmaak".to_owned());
        stated.formatting = Some(String::new());
        assert!(matches!(
            CHANGE_TYPE.code(&stated),
            Err(ServiceError::Unprocessable { .. })
        ));
        let mut stated = saying_more().remove(0);
        if let Some(language) = &mut stated.language {
            "no such language".clone_into(&mut language.code_string);
        }
        assert!(matches!(
            CHANGE_TYPE.code(&stated),
            Err(ServiceError::Unprocessable { .. })
        ));
    }
}
