// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where a JSON text stopped reading, without what stood there.
//!
//! `serde_json` quotes the value it met in a member of another type, and a
//! stored body or an archive holds the record of a patient. No openEHR spec
//! governs a log line: our own design.

use openehr_its::json::JsonParseError;
use serde_json::error::Category;

/// A JSON text that does not read, by the kind of its fault and its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{} at line {line} column {column}", self.fault())]
pub struct UnreadJson {
    category: Category,
    line: usize,
    column: usize,
}

impl UnreadJson {
    /// The kind of the fault in words.
    fn fault(&self) -> &'static str {
        match self.category {
            Category::Io => "the text could not be read",
            Category::Syntax => "the text is no JSON",
            Category::Data => "a value is not of the expected type or a member is not as expected",
            Category::Eof => "the text ends early",
        }
    }
}

impl From<serde_json::Error> for UnreadJson {
    fn from(error: serde_json::Error) -> Self {
        Self {
            category: error.classify(),
            line: error.line(),
            column: error.column(),
        }
    }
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
