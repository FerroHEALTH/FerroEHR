// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list's props: a page of parties with each one's name, kind,
//! identifier, roles and relationships, and the narrowing that chose them.
//!
//! A person's identifier reaches the page as its last four characters only;
//! Reveal reads the rest from the CDR. No specification governs the page:
//! our own design.

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;

use crate::cdr::Failure;
use crate::cdr::parties::{Listed, PartyKind};
use crate::views::part::Part;

/// The characters of a person's identifier the list leaves unmasked.
const UNMASKED: usize = 4;

/// One party of the page, as the page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The party's versioned-object id.
    pub uid: String,
    /// Its name.
    pub name: Option<String>,
    /// Its kind.
    pub kind: Option<PartyKind>,
    /// Who issued its identifier.
    pub issuer: Option<String>,
    /// The whole identifier of a party that is no person.
    pub identifier: Option<String>,
    /// The last characters of a person's identifier.
    pub identifier_last: Option<String>,
    /// The names of the roles it holds.
    pub roles: Vec<String>,
    /// The relationships it holds.
    pub relationships: usize,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("uid", &self.uid)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The last [`UNMASKED`] characters of `id`, empty for an id no longer
/// than that.
#[must_use]
pub fn last_of(id: &str) -> String {
    let count = id.chars().count();
    if count <= UNMASKED {
        return String::new();
    }
    id.chars().skip(count - UNMASKED).collect()
}

impl Row {
    /// The row of `party`, its roles named from `names`.
    #[must_use]
    pub fn of(party: Listed, names: &BTreeMap<String, String>) -> Self {
        let person = party.kind == Some(PartyKind::Person);
        let (issuer, id) = party.identifier.map_or((None, None), |identifier| {
            (identifier.issuer, Some(identifier.id))
        });
        Self {
            uid: party.uid,
            name: party.name,
            kind: party.kind,
            issuer,
            identifier_last: id.as_deref().filter(|_| person).map(last_of),
            identifier: id.filter(|_| !person),
            roles: party
                .roles
                .iter()
                .filter_map(|role| names.get(role).cloned())
                .filter(|name| !name.is_empty())
                .collect(),
            relationships: party.relationships,
        }
    }
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The parties, newest commit first.
    pub rows: Vec<Row>,
    /// The parties of the whole narrowed list.
    pub total: u64,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
    /// How the read of the role names failed, when it did.
    pub roles: Option<Failure>,
}

/// The party list page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Parties {
    /// The search the page shows, empty for the whole list.
    pub search: String,
    /// The kind the list keeps, every kind when `None`.
    pub kind: Option<PartyKind>,
    /// Whether the list keeps only parties that hold a relationship.
    pub related: bool,
    /// The page.
    pub listing: Part<Listing>,
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::cdr::parties::{Identifier, Listed, PartyKind};

    use super::Row;

    fn listed(kind: PartyKind) -> Listed {
        Listed {
            uid: String::from("7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821"),
            kind: Some(kind),
            name: Some(String::from("Pat Example")),
            identifier: Some(Identifier {
                issuer: Some(String::from("example.big")),
                id: String::from("SYN-2210"),
            }),
            roles: vec![String::from("r1"), String::from("r2")],
            relationships: 3,
        }
    }

    #[test]
    fn a_persons_identifier_reaches_the_page_masked() {
        let row = Row::of(listed(PartyKind::Person), &BTreeMap::new());
        assert_eq!(row.identifier, None);
        assert_eq!(row.identifier_last.as_deref(), Some("2210"));
        assert_eq!(row.issuer.as_deref(), Some("example.big"));
    }

    #[test]
    fn another_partys_identifier_is_shown_whole() {
        let row = Row::of(listed(PartyKind::Organisation), &BTreeMap::new());
        assert_eq!(row.identifier.as_deref(), Some("SYN-2210"));
        assert_eq!(row.identifier_last, None);
    }

    #[test]
    fn a_short_identifier_shows_no_character() {
        assert_eq!(super::last_of("W4"), "");
        assert_eq!(super::last_of("ABCDE"), "BCDE");
    }

    #[test]
    fn roles_are_named_from_what_the_cdr_read() {
        let names = BTreeMap::from([(String::from("r2"), String::from("Physician"))]);
        let row = Row::of(listed(PartyKind::Person), &names);
        assert_eq!(row.roles, ["Physician"]);
        assert_eq!(row.relationships, 3);
    }
}
