// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party form's props: what the form shows of a stored party, and the
//! parties "part of" chooses among.
//!
//! A person's identifier reaches the form as its last four characters only;
//! an empty identifier field keeps the stored one. No specification governs
//! the form: our own design.

use std::fmt;

use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::demographic::party::Party;
use serde::Serialize;

use crate::cdr::parties::{
    Listed, PartyKind, elements, id_text, identifier, object_id, parts, text_of,
};
use crate::cdr::party_name::party_name;
use crate::cdr::party_write::PART_OF;
use crate::views::part::Part;
use crate::views::parties::last_of;

/// What the form shows of a stored party.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    /// Its kind.
    pub kind: PartyKind,
    /// Its name.
    pub name: String,
    /// Its type.
    pub kind_text: Option<String>,
    /// Who issued its first identifier.
    pub issuer: Option<String>,
    /// The whole first identifier of a party that is no person.
    pub identifier: Option<String>,
    /// The last characters of a person's first identifier.
    pub identifier_last: Option<String>,
    /// Its first address.
    pub address: Option<String>,
    /// The party it is part of, or for a role the actor that performs it.
    pub part_of: Option<String>,
    /// The version the form edits, the one a save replaces.
    pub version: String,
    /// The number of the version a save commits.
    pub next: Option<u32>,
}

impl fmt::Debug for Draft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Draft")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// A party "part of" chooses.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    /// Its versioned-object id.
    pub uid: String,
    /// Its name.
    pub name: Option<String>,
    /// Its kind.
    pub kind: PartyKind,
}

impl fmt::Debug for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Choice")
            .field("uid", &self.uid)
            .finish_non_exhaustive()
    }
}

impl Choice {
    /// The choices `listed` holds, a party of no known kind left out.
    #[must_use]
    pub fn of(listed: Vec<Listed>) -> Vec<Self> {
        listed
            .into_iter()
            .filter_map(|party| {
                Some(Self {
                    kind: party.kind?,
                    uid: party.uid,
                    name: party.name,
                })
            })
            .collect()
    }
}

/// The form's props.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartyForm {
    /// The party it edits, `None` for a new one.
    pub uid: Option<String>,
    /// What it shows of that party.
    pub draft: Option<Part<Draft>>,
    /// The organisations a party can be part of.
    pub organisations: Part<Vec<Choice>>,
    /// The persons that can perform a role.
    pub persons: Part<Vec<Choice>>,
}

/// The text of the element named `name` among the elements of `structure`.
fn named_text(structure: &ItemStructure, name: &str) -> Option<String> {
    elements(structure).into_iter().find_map(|element| {
        if text_of(&element.name) != name {
            return None;
        }
        match element.value.as_deref()? {
            DataValue::DvText(text) => Some(text_of(text).to_owned()),
            _ => None,
        }
    })
}

impl Draft {
    /// What the form shows of `party`.
    #[must_use]
    pub fn of(party: &Party) -> Self {
        let held = parts(party);
        let person = held.class == PartyKind::Person;
        let found = held.details.and_then(identifier);
        let (issuer, id) = found.map_or((None, None), |identifier| {
            (identifier.issuer, Some(identifier.id))
        });
        let address = held
            .contacts
            .iter()
            .flat_map(|contact| contact.addresses.iter())
            .find_map(|address| named_text(&address.details, "Address"));
        let part_of = match party {
            Party::Role(role) => Some(id_text(&role.performer.id)),
            _ => held
                .relationships
                .iter()
                .find(|relationship| text_of(&relationship.name) == PART_OF)
                .map(|relationship| id_text(&relationship.target.id)),
        };
        let version = held
            .uid
            .map_or_else(String::new, |uid| uid.value().to_owned());
        Self {
            kind: held.class,
            name: party_name(party),
            kind_text: held.details.and_then(|details| named_text(details, "Type")),
            issuer,
            identifier_last: id.as_deref().filter(|_| person).map(last_of),
            identifier: id.filter(|_| !person),
            address,
            part_of: part_of.map(|id| object_id(id).to_owned()),
            next: version
                .rsplit("::")
                .next()
                .and_then(|number| number.parse::<u32>().ok())
                .and_then(|number| number.checked_add(1)),
            version,
        }
    }
}

#[cfg(test)]
mod tests {
    use openehr_its::rest::generated::query::ResultSet;

    use super::Draft;
    use crate::cdr::parties::PartyKind;
    use crate::cdr::party::parties;

    fn drafts() -> Vec<Draft> {
        let set: ResultSet =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/parties.json"))
                .expect("the fixture is a result set");
        parties(&set)
            .expect("every row is a party")
            .iter()
            .map(Draft::of)
            .collect()
    }

    #[test]
    fn a_group_shows_every_part_it_holds() {
        let ward = drafts().swap_remove(1);
        assert_eq!(ward.kind, PartyKind::Group);
        assert_eq!(ward.name, "Ward 4");
        assert_eq!(ward.kind_text.as_deref(), Some("Care unit"));
        assert_eq!(ward.identifier.as_deref(), Some("W4"));
        assert_eq!(ward.address.as_deref(), Some("Building B, floor 4"));
        assert_eq!(
            ward.part_of.as_deref(),
            Some("1f00aa00-0000-4000-8000-000000000001")
        );
        assert_eq!(
            ward.version,
            "1f00aa00-0000-4000-8000-000000000002::example.cdr::3"
        );
        assert_eq!(ward.next, Some(4));
    }

    #[test]
    fn a_persons_identifier_reaches_the_form_masked() {
        let person = drafts().swap_remove(2);
        assert_eq!(person.identifier, None);
        assert_eq!(person.identifier_last.as_deref(), Some("2210"));
    }
}
