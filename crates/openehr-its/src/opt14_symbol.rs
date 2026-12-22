// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The code and the text of an ordinal or scale symbol, whichever of its two
//! shapes a document writes.
//!
//! NOTE: ITS-XML `AM/Release-1.4/OpenehrProfile.xsd`, `ORDINAL_SYMBOL`: "a
//! terminology code, in either of two shapes", a `DV_CODED_TEXT` whose `value`
//! may be empty or absent, or a bare `CODE_PHRASE`.

use crate::opt14::types::OrdinalSymbol;
use openehr_base::v1_3::base_types::terminology::code_phrase::CodePhrase;

impl OrdinalSymbol {
    /// The code the symbol stands for.
    #[must_use]
    pub const fn code(&self) -> &CodePhrase {
        match self {
            Self::CodedText(text) => &text.defining_code,
            Self::CodePhrase(code) => code,
        }
    }

    /// The text written beside the code, `None` when there is none or it is
    /// empty: the schema says "an empty or absent value means that no text is
    /// given".
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::CodedText(text) => text.value.as_deref(),
            Self::CodePhrase(code) => code.preferred_term.as_deref(),
        }
        .filter(|text| !text.is_empty())
    }
}
