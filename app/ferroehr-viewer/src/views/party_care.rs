// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party's Care tab.
//!
//! It lists the care relationships that reach the party as carer, each with
//! its patient, its care role, its first day and who holds it.
//!
//! A relationship reaches a party that is its target, and a professional
//! through the care team or unit it names. The members of that team are the
//! `PERSON`s that are the source of a live membership of it (draft access
//! control package, Care Relationships). A patient's identifier reaches the
//! page as its last characters only. No specification governs the page: our
//! own design.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use jiff::civil::Date;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use serde::Serialize;

use crate::cdr::parties::{Listed, PartyKind, id_text, object_id};
use crate::cdr::party_name::party_name;
use crate::views::care::{Path, Role, State, days_of, role_of, state_on};
use crate::views::parties::last_of;

/// The team or unit whose members hold a relationship.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Team {
    /// Its versioned-object id.
    pub uid: String,
    /// Its name, when the CDR answers the party.
    pub name: Option<String>,
    /// How many persons are its members today.
    pub members: usize,
}

impl fmt::Debug for Team {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Team")
            .field("members", &self.members)
            .finish_non_exhaustive()
    }
}

/// One care relationship that reaches the party.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The versioned-object id of the patient's `PERSON`.
    pub patient: String,
    /// The patient's name, when the CDR answers the party.
    pub name: Option<String>,
    /// The last characters of the patient's identifier.
    pub identifier_last: Option<String>,
    /// The care role.
    pub role: Option<Role>,
    /// The first day it holds.
    pub from: Option<String>,
    /// The team whose members hold it, `None` when the carer does itself.
    pub team: Option<Team>,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("team", &self.team)
            .finish_non_exhaustive()
    }
}

/// A page of the relationships that reach the party.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CareList {
    /// The relationships, in the CDR's order.
    pub rows: Vec<Row>,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
    /// Whether the page is full, so another may follow: the CDR counts none.
    pub more: bool,
}

/// The versioned-object id of the party `relationship` is about: a patient, or
/// the member of a team.
#[must_use]
pub fn source_of(relationship: &PartyRelationship) -> &str {
    object_id(id_text(&relationship.source.id))
}

/// The versioned-object id of the team or unit whose members hold
/// `relationship`, `None` when its target is the carer.
#[must_use]
pub fn team_of(relationship: &PartyRelationship) -> Option<&str> {
    match Path::of(&relationship.target.r#type) {
        Path::Team => Some(object_id(id_text(&relationship.target.id))),
        Path::Direct => None,
    }
}

/// How many `PERSON`s are the source of one of `memberships` that holds on
/// the day `on`.
#[must_use]
pub fn members(memberships: &[PartyRelationship], on: Date) -> usize {
    memberships
        .iter()
        .filter(|membership| {
            membership.source.r#type == PartyKind::Person.class()
                && state_on(membership, on) == State::Live
        })
        .map(source_of)
        .collect::<BTreeSet<_>>()
        .len()
}

impl Row {
    /// The row of `relationship`, its patient and its team read from
    /// `parties` and the team's members from `members`.
    #[must_use]
    pub fn of(
        relationship: &PartyRelationship,
        parties: &BTreeMap<String, Party>,
        members: &BTreeMap<String, usize>,
    ) -> Self {
        let uid = source_of(relationship);
        let patient = parties.get(uid);
        let identifier = patient
            .and_then(|party| Listed::of_party(party).ok())
            .and_then(|listed| listed.identifier);
        let (from, _) = days_of(relationship);
        Self {
            patient: uid.to_owned(),
            name: patient.map(party_name),
            identifier_last: identifier.map(|identifier| last_of(&identifier.id)),
            role: role_of(relationship),
            from,
            team: team_of(relationship).map(|team| Team {
                uid: team.to_owned(),
                name: parties.get(team).map(party_name),
                members: members.get(team).copied().unwrap_or_default(),
            }),
        }
    }
}
