// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Statement text built from our own pieces and numbers alone (#6921).
//!
//! A statement whose shape varies with a count, such as a placeholder number
//! or a CTE index, is written through [`SqlText`]. Its only inputs are
//! `&'static str` pieces and `usize` numbers, so no request or stored text
//! can reach a statement through it: such text is never `'static`, and every
//! value a statement reads is bound. No openEHR spec governs the SQL: our own
//! design.

use std::fmt::Write as _;

/// The text of one SQL statement or fragment, written from `&'static str`
/// pieces, placeholder numbers and CTE indices.
///
/// It takes no `&str` of a shorter life, no `String`, no `Display` and no
/// generic, and it implements no `std::fmt::Write`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SqlText {
    text: String,
}

impl SqlText {
    /// Empty text.
    pub(crate) const fn new() -> Self {
        Self {
            text: String::new(),
        }
    }

    /// Writes the piece `piece`.
    pub(crate) fn push(&mut self, piece: &'static str) -> &mut Self {
        self.text.push_str(piece);
        self
    }

    /// Writes the placeholder `$number`.
    pub(crate) fn param(&mut self, number: usize) -> &mut Self {
        self.text.push('$');
        self.index(number)
    }

    /// Writes `number` in decimal, as the index of a CTE name.
    pub(crate) fn index(&mut self, number: usize) -> &mut Self {
        // NOTE: Rust std `impl Write for String`, writing to a `String` never fails.
        let _ = write!(self.text, "{number}");
        self
    }

    /// Writes the text of `other`, itself written from our own pieces.
    pub(crate) fn append(&mut self, other: &Self) -> &mut Self {
        self.text.push_str(&other.text);
        self
    }

    /// The statement text.
    #[must_use]
    pub(crate) fn finish(self) -> String {
        self.text
    }
}

#[cfg(test)]
mod tests {
    use super::SqlText;

    #[test]
    fn pieces_numbers_and_indices_are_written_in_order() {
        let mut other = SqlText::new();
        other.push(" FROM a");
        let mut sql = SqlText::new();
        sql.push("SELECT ")
            .param(7)
            .push(", a")
            .index(12)
            .push(".id, ")
            .param(0)
            .append(&other);
        assert_eq!(sql.finish(), "SELECT $7, a12.id, $0 FROM a");
    }
}
