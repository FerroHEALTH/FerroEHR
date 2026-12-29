// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! When two code strings are one code of their terminology.

use openehr_base::language::same_language;

/// The published id of the `languages` code set.
const LANGUAGES: &str = "ISO_639-1";

/// Whether `a` and `b` are the same code of `terminology`: written the same way,
/// or, for a code of the `languages` code set, the [`same_language`].
///
/// The other code sets are read as written; only `languages` says of its codes
/// that they are case-insensitive (TERM `SupportTerminology`).
#[must_use]
pub fn same_code(terminology: Option<&str>, a: &str, b: &str) -> bool {
    let of_languages = |id: &str| {
        let name = id.split_once('(').map_or(id, |(name, _)| name);
        name.trim_end().eq_ignore_ascii_case(LANGUAGES)
    };
    a == b || (terminology.is_some_and(of_languages) && same_language(a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_language_is_the_same_code_in_another_case() {
        assert!(same_code(Some("ISO_639-1"), "pt-PT", "pt-pt"));
        assert!(same_code(Some("ISO_639-1(2002)"), "EN", "en"));
        assert!(!same_code(Some("ISO_639-1"), "pt-BR", "pt-PT"));
        for terminology in [None, Some("local"), Some("ISO_3166-1"), Some("ICD10")] {
            assert!(!same_code(terminology, "NL", "nl"), "{terminology:?}");
            assert!(same_code(terminology, "NL", "NL"), "{terminology:?}");
        }
    }
}
