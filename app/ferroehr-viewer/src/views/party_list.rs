// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list's props: a page of parties, each with what tells it from
//! the next, and the search and kind that chose them.
//!
//! An identifier the CDR masked reaches the page as its last four characters
//! only; Reveal reads the rest. No specification governs the page: our own
//! design.

use std::fmt;

use serde::Serialize;

use crate::cdr::parties::PartyKind;
use crate::cdr::party_list::{Described, Entry, Identified, PartyList};
use crate::cdr::patients::NameUnknown;
use crate::views::part::Part;
use crate::views::parties::last_of;
use crate::views::patients::Window;

/// The identifier a party is shown by.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    /// Who issued it.
    pub issuer: Option<String>,
    /// The whole identifier, when the CDR gave it.
    pub id: Option<String>,
    /// The last characters of one the CDR masked.
    pub last: Option<String>,
}

impl fmt::Debug for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shown")
            .field("masked", &self.last.is_some())
            .finish_non_exhaustive()
    }
}

impl From<Identified> for Shown {
    fn from(identifier: Identified) -> Self {
        let Identified { issuer, id, masked } = identifier;
        if masked {
            Self {
                issuer,
                last: Some(last_of(&id)),
                id: None,
            }
        } else {
            Self {
                issuer,
                id: Some(id),
                last: None,
            }
        }
    }
}

/// One party as the page names it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Named {
    /// The party's versioned-object id.
    pub uid: String,
    /// Its kind.
    pub kind: PartyKind,
    /// The type of party, unless its name or its kind says the same.
    pub r#type: Option<String>,
    /// Its own name, the parts of one joined.
    pub name: Option<String>,
    /// Why it shows no name, when it holds one.
    pub name_unknown: Option<NameUnknown>,
    /// The identifier it is shown by.
    pub identifier: Option<Shown>,
    /// The codes of the operations a role grants.
    pub grants: Vec<String>,
    /// Whether it is archived.
    pub archived: bool,
}

impl fmt::Debug for Named {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Named")
            .field("uid", &self.uid)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl From<Described> for Named {
    fn from(party: Described) -> Self {
        let joined = (!party.name_parts.is_empty()).then(|| party.name_parts.join(" "));
        let name = party.name.or(joined);
        Self {
            uid: party.uid,
            kind: party.kind,
            r#type: party.r#type.filter(|held| {
                Some(held) != name.as_ref() && !held.eq_ignore_ascii_case(party.kind.class())
            }),
            name_unknown: party.name_unknown.filter(|_| name.is_none()),
            name,
            identifier: party.identifiers.into_iter().next().map(Shown::from),
            grants: party.grants,
            archived: party.archived_at.is_some(),
        }
    }
}

/// One row of the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// The party.
    #[serde(flatten)]
    pub party: Named,
    /// Who performs a role, when the user may read that party.
    pub performer: Option<Named>,
    /// The roles it lists.
    pub roles: Vec<Named>,
    /// The relationships the party itself holds.
    pub relationships: usize,
}

impl From<Entry> for Row {
    fn from(entry: Entry) -> Self {
        Self {
            party: entry.party.into(),
            performer: entry.performer.map(Named::from),
            roles: entry.roles.into_iter().map(Named::from).collect(),
            relationships: entry.relationships,
        }
    }
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The parties, the newest commit first.
    pub rows: Vec<Row>,
    /// The parties of the whole narrowed list.
    pub total: u64,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
}

impl Listing {
    /// The page `list` the CDR answered for `window`.
    #[must_use]
    pub fn of(list: PartyList, window: Window) -> Self {
        Self {
            rows: list.parties.into_iter().map(Row::from).collect(),
            total: list.total,
            index: window.index,
            size: window.size,
        }
    }
}

/// The party list page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Parties {
    /// The search the page shows, empty for the whole list.
    pub search: String,
    /// The kind the list keeps, every kind when `None`.
    pub kind: Option<PartyKind>,
    /// The page.
    pub listing: Part<Listing>,
}

#[cfg(test)]
mod tests {
    use crate::cdr::parties::PartyKind;
    use crate::cdr::party_list::{Described, Identified};
    use crate::cdr::patients::NameUnknown;

    use super::Named;

    fn person() -> Described {
        Described {
            uid: String::from("7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821"),
            kind: PartyKind::Person,
            r#type: Some(String::from("Healthcare professional")),
            name: None,
            name_unknown: None,
            name_parts: Vec::new(),
            identifiers: vec![Identified {
                issuer: None,
                id: String::from("ada"),
                masked: false,
            }],
            grants: Vec::new(),
            archived_at: None,
        }
    }

    #[test]
    fn a_party_without_a_name_keeps_its_type_apart() {
        let shown = Named::from(person());
        assert_eq!(shown.name, None);
        assert_eq!(shown.r#type.as_deref(), Some("Healthcare professional"));
        let identifier = shown.identifier.expect("the login");
        assert_eq!(
            (identifier.id.as_deref(), identifier.last),
            (Some("ada"), None)
        );
    }

    #[test]
    fn the_parts_of_a_name_are_joined_and_several_names_are_told() {
        let mut party = person();
        party.name_unknown = Some(NameUnknown::Parts);
        party.name_parts = vec![String::from("Alice"), String::from("Bloom")];
        let shown = Named::from(party);
        assert_eq!(
            (shown.name.as_deref(), shown.name_unknown),
            (Some("Alice Bloom"), None)
        );

        let mut party = person();
        party.name_unknown = Some(NameUnknown::Several);
        let shown = Named::from(party);
        assert_eq!(
            (shown.name, shown.name_unknown),
            (None, Some(NameUnknown::Several))
        );
    }

    #[test]
    fn a_type_that_repeats_the_name_or_the_kind_is_left_out() {
        let mut party = person();
        party.name = party.r#type.clone();
        assert_eq!(Named::from(party).r#type, None);

        let mut party = person();
        party.r#type = Some(String::from("person"));
        assert_eq!(Named::from(party).r#type, None);
    }

    #[test]
    fn a_masked_identifier_keeps_its_last_characters_alone() {
        let mut party = person();
        for (id, last) in [("****2210", "2210"), ("****", "")] {
            party.identifiers = vec![Identified {
                issuer: None,
                id: String::from(id),
                masked: true,
            }];
            let shown = Named::from(party.clone()).identifier.expect("one");
            assert_eq!((shown.id, shown.last.as_deref()), (None, Some(last)));
        }
    }
}
