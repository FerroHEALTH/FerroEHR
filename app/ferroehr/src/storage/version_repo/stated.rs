// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a sender stated beside the openEHR code of a `change_type` or a
//! `lifecycle_state`, as the two columns behind each code hold it.
//!
//! No openEHR spec governs the storage: our own design.

use openehr_rm::prelude::DvCodedText;

use crate::storage::error::StorageError;

/// The character between the text and the whole statement in a `coded_column!`:
/// no text holds a control character, and `jsonb` writes one as an escape.
const SEPARATOR: char = '\u{1f}';

/// The statement beside a code, where it says more than openEHR's English rubric.
#[derive(Debug, Clone, PartialEq)]
pub struct Stated {
    /// The text, where it is not openEHR's English rubric of the code.
    pub text: Option<String>,
    /// The whole `DV_CODED_TEXT`, where it states more than a code and a text:
    /// `mappings`, `formatting`, `hyperlink`, `language` or `encoding` (RM
    /// `data_types` `DV_TEXT`), `defining_code.preferred_term` or the version of
    /// the terminology (`CODE_PHRASE`).
    pub whole: Option<Box<DvCodedText>>,
}

impl Stated {
    /// A statement of `text` alone.
    #[must_use]
    pub fn of_text(text: String) -> Self {
        Self {
            text: Some(text),
            whole: None,
        }
    }

    /// The two columns `stated` is stored in, as the one `text[]` parameter a
    /// commit binds: the text, then the whole statement as canonical JSON.
    pub(crate) fn columns(stated: Option<&Self>) -> Option<Vec<Option<String>>> {
        stated.map(|stated| {
            let whole = stated.whole.as_deref();
            vec![
                stated.text.clone(),
                whole.map(openehr_its::json::to_canonical_json),
            ]
        })
    }

    /// The statement the two columns hold, `None` where both are empty.
    ///
    /// # Errors
    /// [`StorageError::BodyDecode`] when `whole` is not a `DV_CODED_TEXT`.
    pub(crate) fn of_columns(
        text: Option<String>,
        whole: Option<&str>,
    ) -> Result<Option<Self>, StorageError> {
        let whole = whole
            .map(serde_json::from_str)
            .transpose()
            .map_err(StorageError::BodyDecode)?
            .map(Box::new);
        Ok((text.is_some() || whole.is_some()).then_some(Self { text, whole }))
    }

    /// The statement an archived row holds, `None` where it has neither member.
    ///
    /// # Errors
    /// As [`Self::of_columns`].
    pub(crate) fn of_archive(
        text: Option<String>,
        whole: Option<&serde_json::Value>,
    ) -> Result<Option<Self>, StorageError> {
        Self::of_columns(text, whole.map(ToString::to_string).as_deref())
    }

    /// The code and the statement a `coded_column!` holds. A code is digits, so
    /// the first space ends it.
    ///
    /// # Errors
    /// As [`Self::of_columns`].
    pub(super) fn of_coded(coded: &str) -> Result<(String, Option<Self>), StorageError> {
        let (coded, whole) = match coded.split_once(SEPARATOR) {
            Some((coded, whole)) => (coded, Some(whole)),
            None => (coded, None),
        };
        let (code, text) = match coded.split_once(' ') {
            Some((code, text)) => (code, Some(text.to_owned())),
            None => (coded, None),
        };
        Ok((code.to_owned(), Self::of_columns(text, whole)?))
    }
}
