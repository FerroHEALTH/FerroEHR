// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A stored value its template does not allow.
//!
//! The field that holds it stays open, since only another value or none saves
//! the composition: the CDR judges the whole of it. No specification governs
//! how a client edits a composition: our own design (#8276).

use serde::Serialize;

use crate::cdr::compose::FlatDocument;
use crate::views::form::refusal::Refusal;
use crate::views::form::{Field, Input, text_of};

/// A stored value outside the list of an input, or a code of a terminology
/// the template excludes.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Unlisted {
    /// The key of the input that holds it.
    pub key: String,
    /// The text the input holds.
    pub value: String,
    /// The text a person knows it by.
    pub label: String,
}

impl std::fmt::Debug for Unlisted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unlisted")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl Field {
    /// Whether `input` asks the code of a coded value.
    pub(super) fn is_code(&self, input: &Input) -> bool {
        match self.rm_type.as_str() {
            "DV_CODED_TEXT" => input.suffix.as_deref() == Some("code"),
            "DV_ORDINAL" | "DV_SCALE" => input.suffix.is_none(),
            _ => false,
        }
    }

    /// The value `document` holds outside the list of its input, or the code of
    /// the terminology [`Field::foreign`] names.
    pub(crate) fn refused(&self, document: &FlatDocument) -> Option<Unlisted> {
        let is_refused = |input: &Input, text: &str| {
            input.value(text) == Err(Refusal::Choice)
                || (self.foreign.is_some() && self.is_code(input))
        };
        let (input, value) = self
            .inputs
            .iter()
            .filter_map(|input| Some((input, self.held(input, document)?)))
            .find(|(input, text)| is_refused(input, text))?;
        let label = document
            .get(&format!("{}|value", self.key))
            .filter(|_| self.is_code(input))
            .map_or_else(
                || value.clone(),
                |name| format!("{} ({value})", text_of(name)),
            );
        Some(Unlisted {
            key: input.key.clone(),
            value,
            label,
        })
    }
}
