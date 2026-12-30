// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where a JSON text stopped reading, without what stood there.
//!
//! `serde_json` quotes the value it met in a member of another type, and a
//! stored body or an archive holds the record of a patient. The name of a member
//! that is missing is no such value: it is a word of the type that is read. No
//! openEHR spec governs a log line: our own design.

use std::borrow::Cow;

use openehr_its::json::JsonParseError;
use serde_json::error::Category;

/// A JSON text that does not read, by the kind of its fault, the member it lacks
/// and its place.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{} at line {line} column {column}", self.fault())]
pub struct UnreadJson {
    category: Category,
    missing: Option<String>,
    line: usize,
    column: usize,
}

impl UnreadJson {
    /// The kind of the fault in words.
    fn fault(&self) -> Cow<'static, str> {
        if let Some(member) = &self.missing {
            return Cow::Owned(format!("the member `{member}` is missing"));
        }
        Cow::Borrowed(match self.category {
            Category::Io => "the text could not be read",
            Category::Syntax => "the text is no JSON",
            Category::Data => "a value is not of the expected type or a member is not as expected",
            Category::Eof => "the text ends early",
        })
    }
}

impl From<serde_json::Error> for UnreadJson {
    fn from(error: serde_json::Error) -> Self {
        Self {
            category: error.classify(),
            missing: missing_member(&error),
            line: error.line(),
            column: error.column(),
        }
    }
}

/// The name of the member `error` says is missing.
///
/// Only the whole sentence of `serde::de::Error::missing_field`, whose name is a
/// `&'static str` of the type that is read, is taken, and only a name of the letters
/// such a name has. Any other sentence may quote a value and gives nothing.
fn missing_member(error: &serde_json::Error) -> Option<String> {
    if error.classify() != Category::Data {
        return None;
    }
    let said = error.to_string();
    let place = format!("` at line {} column {}", error.line(), error.column());
    let member = said.strip_prefix("missing field `")?.strip_suffix(&place)?;
    let named = |c: char| c.is_ascii_alphanumeric() || c == '_';
    (!member.is_empty() && member.chars().all(named)).then(|| member.to_owned())
}

/// A stored canonical body that does not read as its RM class, by the path and
/// the place of the fault.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the body does not read as its RM class at ${}{}", self.path.join(""), self.place())]
pub struct UnreadBody {
    path: Vec<String>,
    location: Option<(usize, usize)>,
}

impl UnreadBody {
    /// The line and column in words, where the reader had a text.
    fn place(&self) -> String {
        self.location
            .map_or_default(|(line, column)| format!(", line {line} column {column}"))
    }
}

impl From<JsonParseError> for UnreadBody {
    fn from(error: JsonParseError) -> Self {
        Self {
            path: error.path().to_vec(),
            location: error.location(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_of_the_wrong_type_is_placed_and_not_quoted() {
        let met = serde_json::from_str::<Vec<u8>>("[1,\n \"Invented Name\"]")
            .expect_err("a name is no number");
        assert!(met.to_string().contains("Invented Name"), "{met}");
        let kept = UnreadJson::from(met);
        assert_eq!(
            kept.to_string(),
            "a value is not of the expected type or a member is not as expected at line 2 column 16"
        );
        assert!(!format!("{kept:?}").contains("Invented Name"));
    }

    /// A record of an archive, with one member of its own.
    #[derive(Debug, serde::Deserialize)]
    struct Held {
        #[expect(dead_code, reason = "only read into")]
        signature_client_supplied: bool,
    }

    #[test]
    fn a_missing_member_is_named() {
        let met = serde_json::from_str::<Held>(r#"{"other": "Invented Name"}"#)
            .expect_err("the member is missing");
        assert_eq!(
            UnreadJson::from(met).to_string(),
            "the member `signature_client_supplied` is missing at line 1 column 26"
        );
    }

    /// Refuses the text it reads with a sentence that quotes it.
    #[derive(Debug)]
    struct Quoting;

    impl<'de> serde::Deserialize<'de> for Quoting {
        fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
            let said = String::deserialize(reader)?;
            Err(serde::de::Error::custom(said))
        }
    }

    /// A sentence of another kind may quote what stood in the text, also where it opens
    /// as the one of a missing member does.
    #[test]
    fn a_sentence_that_is_not_of_a_missing_member_names_nothing() {
        for said in [
            "missing field `Invented Name`",
            "missing field `a` of `Invented`",
            "missing field Invented",
            "unknown field `Invented`, expected `signature_client_supplied`",
        ] {
            let text = serde_json::to_string(said).expect("a JSON text");
            let met = serde_json::from_str::<Quoting>(&text).expect_err("it refuses every text");
            assert!(met.to_string().contains("Invented"), "{met}");
            let kept = UnreadJson::from(met);
            assert!(!kept.to_string().contains("Invented"), "{kept}");
            assert!(!format!("{kept:?}").contains("Invented"), "{kept:?}");
        }
    }

    #[test]
    fn a_body_that_is_no_rm_value_is_placed_and_not_quoted() {
        use openehr_rm::v1_2::data_types::quantity::dv_quantity::DvQuantity;

        let met = openehr_its::json::from_canonical_json::<DvQuantity>(
            r#"{"_type": "DV_QUANTITY", "magnitude": "Invented Name", "units": "kg"}"#,
        )
        .expect_err("a name is no magnitude");
        assert!(met.to_string().contains("Invented Name"), "{met}");
        let kept = UnreadBody::from(met);
        assert!(kept.to_string().contains("magnitude"), "{kept}");
        assert!(!kept.to_string().contains("Invented Name"), "{kept}");
        assert!(!format!("{kept:?}").contains("Invented Name"));
    }
}
