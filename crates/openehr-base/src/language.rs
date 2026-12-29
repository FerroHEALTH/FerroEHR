// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! When two language tags are one language.
//!
//! TERM `SupportTerminology`, the `languages` code set: "Tags are
//! case-insensitive; the conventional form uses an uppercase region subtag, e.g.
//! \"pt-PT\"". RFC 5646 §2.1.1 says the same. A tag is kept as it was written;
//! only the comparison ignores its case.

use std::collections::BTreeMap;

/// Whether `a` and `b` are the same language tag, whatever their case.
#[must_use]
pub fn same_language(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The entry of `by_language` for `language`: the one written the same way, else
/// one whose key is the [`same_language`].
#[must_use]
pub fn in_language<'m, V>(by_language: &'m BTreeMap<String, V>, language: &str) -> Option<&'m V> {
    by_language.get(language).or_else(|| {
        by_language
            .iter()
            .find_map(|(key, value)| same_language(key, language).then_some(value))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_the_same_in_any_case_and_no_other_tag() {
        assert!(same_language("pt-PT", "pt-pt"));
        assert!(same_language("EN", "en"));
        assert!(!same_language("pt", "pt-PT"));
        assert!(!same_language("pt-BR", "pt-PT"));
    }

    #[test]
    fn an_entry_written_the_same_way_comes_first() {
        let names: BTreeMap<String, u8> = [("pt-PT", 1), ("pt-pt", 2)]
            .map(|(k, v)| (k.to_owned(), v))
            .into();
        assert_eq!(in_language(&names, "pt-pt"), Some(&2));
        assert_eq!(in_language(&names, "PT-PT"), Some(&1));
        assert_eq!(in_language(&names, "pt"), None);
    }
}
