// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list's props: a page of parties, each with what tells it from
//! the next, and the search and kind that chose them.
//!
//! An identifier that may be a patient's reaches the page as its last four
//! characters only; Reveal reads the rest. No specification governs the page:
//! our own design.

use std::collections::BTreeMap;
use std::fmt;

use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::demographic::party::Party;
use serde::Serialize;

use crate::cdr::CdrError;
use crate::cdr::grants::RoleGrant;
use crate::cdr::parties::{
    Parts, PartyKind, id_text, identifiers, object_id, parts, shows_whole, text_of,
};
use crate::cdr::party_name::identity_name;
use crate::views::part::Part;
use crate::views::parties::last_of;

/// The identifier a party is shown by.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    /// Who issued it.
    pub issuer: Option<String>,
    /// The whole identifier, when it may be shown.
    pub id: Option<String>,
    /// The last characters of one that is masked.
    pub last: Option<String>,
}

impl fmt::Debug for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shown")
            .field("masked", &self.last.is_some())
            .finish_non_exhaustive()
    }
}

impl Shown {
    /// `identifier` of the party `held`, whole only where it is no patient's.
    fn of(held: &Parts<'_>, identifier: &DvIdentifier) -> Self {
        let whole = shows_whole(held, identifier);
        Self {
            issuer: identifier.issuer.clone(),
            id: whole.then(|| identifier.id.clone()),
            last: (!whole).then(|| last_of(&identifier.id)),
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
    /// The name its identities hold.
    pub name: Option<String>,
    /// The identifier it is shown by.
    pub identifier: Option<Shown>,
    /// The codes of the operations a role grants.
    pub grants: Vec<String>,
}

impl fmt::Debug for Named {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Named")
            .field("uid", &self.uid)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl Named {
    /// What `party` is called, one that signs a professional in shown first
    /// of its identifiers.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when it carries no version id.
    pub fn of(party: &Party) -> Result<Self, CdrError> {
        let held = parts(party);
        let uid = object_id(held.uid.ok_or(CdrError::Shape)?.value()).to_owned();
        let name = identity_name(party);
        let grants = match party {
            Party::Role(_) => RoleGrant::of(party)?,
            _ => None,
        };
        let mut codes: Vec<String> = Vec::new();
        for grant in grants.into_iter().flat_map(|role| role.grants) {
            if !codes.contains(&grant.operation.code) {
                codes.push(grant.operation.code);
            }
        }
        let identifiers = || held.details.into_iter().flat_map(identifiers);
        Ok(Self {
            uid,
            kind: held.class,
            r#type: Some(text_of(held.name).to_owned()).filter(|own| {
                Some(own) != name.as_ref() && !own.eq_ignore_ascii_case(held.class.class())
            }),
            name,
            identifier: identifiers()
                .find(|one| shows_whole(&held, one))
                .or_else(|| identifiers().next())
                .map(|one| Shown::of(&held, one)),
            grants: codes,
        })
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

/// The ids of the parties `party` names beside itself in the list: who
/// performs it, for a role, and the roles it lists.
pub fn beside(party: &Party) -> impl Iterator<Item = String> {
    let held = parts(party);
    held.performer
        .into_iter()
        .chain(held.roles)
        .map(|named| object_id(id_text(&named.id)).to_owned())
}

/// The party `reference` names, from the parties `read`, `None` when the user
/// may not read it.
///
/// # Errors
/// Returns [`CdrError::Shape`] when that party carries no version id.
pub fn named(
    reference: &PartyRef,
    read: &BTreeMap<String, Party>,
) -> Result<Option<Named>, CdrError> {
    read.get(object_id(id_text(&reference.id)))
        .map(Named::of)
        .transpose()
}

impl Row {
    /// The row of `party`, its performer and its roles told from the parties
    /// `read`.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a party carries no version id.
    pub fn of(party: &Party, read: &BTreeMap<String, Party>) -> Result<Self, CdrError> {
        let held = parts(party);
        Ok(Self {
            party: Named::of(party)?,
            performer: held
                .performer
                .map_or(Ok(None), |performer| named(performer, read))?,
            roles: held
                .roles
                .iter()
                .filter_map(|role| named(role, read).transpose())
                .collect::<Result<_, _>>()?,
            relationships: held.relationships.len(),
        })
    }
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The parties, newest first.
    pub rows: Vec<Row>,
    /// The parties of the whole narrowed list.
    pub total: u64,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
    /// How many relationships are stored on their own with a party of the page
    /// at either end, by its id, care relationships left out.
    pub apart: Part<BTreeMap<String, usize>>,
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
    use std::collections::BTreeMap;

    use openehr_its::rest::generated::query::ResultSet;
    use openehr_rm::v1_2::demographic::party::Party;

    use super::{Named, Row, beside};

    /// The professionals and roles of `login-parties.json`, by their ids.
    fn logins() -> BTreeMap<String, Party> {
        serde_json::from_str(include_str!("../../tests/fixtures/cdr/login-parties.json"))
            .expect("the parties")
    }

    /// The party of `logins` whose id ends in `last`.
    fn login(last: &str) -> Party {
        logins()
            .into_iter()
            .find_map(|(uid, party)| uid.ends_with(last).then_some(party))
            .expect("the party")
    }

    #[test]
    fn a_professional_without_a_name_keeps_its_type_apart_and_shows_its_login() {
        let shown = Named::of(&login("00000000021")).expect("a party");
        assert_eq!(shown.name, None);
        assert_eq!(shown.r#type.as_deref(), Some("Healthcare professional"));
        let identifier = shown.identifier.expect("the login");
        assert_eq!(
            (identifier.id.as_deref(), identifier.last),
            (Some("ada"), None)
        );
    }

    #[test]
    fn a_grant_tells_its_operation_and_its_holder() {
        let grant = login("00000000033");
        let row = Row::of(&grant, &logins()).expect("a row");
        assert_eq!(row.party.grants, ["hold_scopes"]);
        assert_eq!(row.party.r#type, None, "the name says the same");
        let holder = row.performer.expect("the holder");
        assert_eq!(
            holder.name.as_deref(),
            Some("Cleopatra-Wilhelmina van den Bergh-Oosterhuis Example")
        );
        assert_eq!(beside(&grant).collect::<Vec<_>>(), [holder.uid]);

        let hidden = Row::of(&grant, &BTreeMap::new()).expect("a row");
        assert_eq!(hidden.performer, None, "a holder the user may not read");
    }

    #[test]
    fn a_person_of_another_archetype_keeps_the_last_characters_alone() {
        let set: ResultSet =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/parties.json"))
                .expect("a result set");
        let party = crate::cdr::party::parties(&set)
            .expect("the parties")
            .swap_remove(2);
        let shown = Named::of(&party).expect("a party");
        assert_eq!(shown.name.as_deref(), Some("Dr Pat Example"));
        assert_eq!(shown.r#type, None, "the kind says the same");
        let identifier = shown.identifier.expect("one");
        assert_eq!(
            (identifier.id, identifier.last.as_deref()),
            (None, Some("2210"))
        );
    }
}
