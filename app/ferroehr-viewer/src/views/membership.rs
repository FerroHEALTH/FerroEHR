// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The props of one membership's page: who is a member of which team, in
//! which role and for how long, and who keeps it. No specification governs
//! the page: our own design.

use std::collections::BTreeMap;
use std::fmt;

use jiff::civil::Date;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use serde::Serialize;

use crate::cdr::care_edit::shown_days;
use crate::cdr::membership::{provisioned, role, takes_a_role};
use crate::cdr::parties::{id_text, object_id};
use crate::views::care::{Role, Span, State};

/// One end of a membership.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct End {
    /// The party's versioned-object id.
    pub uid: String,
    /// Its name, `None` when the CDR did not name it.
    pub name: Option<String>,
}

impl fmt::Debug for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("End").finish_non_exhaustive()
    }
}

/// One membership.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    /// The version shown, the one a write replaces.
    pub version: Option<String>,
    /// The member.
    pub member: End,
    /// The team or unit.
    pub team: End,
    /// The member's role in the team.
    pub role: Option<Role>,
    /// The terminology of the role's code.
    pub terminology: Option<String>,
    /// Whether the viewer writes the role: another system's membership holds
    /// elements of its own.
    pub takes_role: bool,
    /// The first day, as stored.
    pub from: Option<String>,
    /// The last day, as stored, `None` while it is open.
    pub until: Option<String>,
    /// The first day the form shows.
    pub from_day: Option<String>,
    /// The last day the form shows.
    pub until_day: Option<String>,
    /// Whether it holds.
    pub state: State,
    /// Whether an identity provider keeps it, so it is not changed here.
    pub provisioned: bool,
}

impl fmt::Debug for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Detail")
            .field("state", &self.state)
            .field("provisioned", &self.provisioned)
            .finish_non_exhaustive()
    }
}

/// The versioned-object ids of the member and the team of `relationship`.
#[must_use]
pub fn ends(relationship: &PartyRelationship) -> [String; 2] {
    [&relationship.source, &relationship.target].map(|end| object_id(id_text(&end.id)).to_owned())
}

impl Detail {
    /// The membership `relationship` on the day `on`, its ends named from
    /// `names`.
    #[must_use]
    pub fn of(
        relationship: &PartyRelationship,
        names: &BTreeMap<String, String>,
        on: Date,
    ) -> Self {
        let [member, team] = ends(relationship).map(|uid| End {
            name: names.get(&uid).cloned(),
            uid,
        });
        let held = role(relationship);
        let Span {
            from, until, state, ..
        } = Span::of(relationship, on);
        let (from_day, until_day) = shown_days(relationship);
        Self {
            version: relationship.uid.as_ref().map(|uid| uid.value().to_owned()),
            member,
            team,
            role: held.map(Role::of),
            terminology: held.and_then(|role| match role {
                DvText::DvCodedText(role) => Some(role.defining_code.terminology_id.value.clone()),
                DvText::DvText(_) => None,
            }),
            takes_role: takes_a_role(relationship),
            from,
            until,
            from_day: from_day.map(|day| day.to_string()),
            until_day: until_day.map(|day| day.to_string()),
            state,
            provisioned: provisioned(relationship),
        }
    }
}
