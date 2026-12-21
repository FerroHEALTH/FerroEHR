// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's care page props: each care relationship of the subject with
//! its carer, care role, period, path and state on the day the list is
//! read for.
//!
//! A care relationship is an `under_care_of` `PARTY_RELATIONSHIP` whose
//! `target` is the carer and whose `details` hold the `care_role` and the
//! `provider` (draft access control package, Care Relationships). The
//! elements are read by the code of their name, never by an archetype path.

use std::fmt;

use jiff::civil::Date;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use serde::Serialize;

use crate::views::part::Part;

/// How the carer holds the relationship.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Path {
    /// The target is a `PERSON` or a `ROLE`: the professional holds it.
    Direct,
    /// The target is a `GROUP` or an `ORGANISATION` unit: its members hold
    /// it through their membership.
    Team,
}

/// Where the relationship stands on the day the list is read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// Its period holds the day.
    Live,
    /// Its period starts after the day.
    Planned,
    /// Its period ended before the day.
    Ended,
}

/// A care role: the text and the code of its `DV_CODED_TEXT`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Role {
    /// The term's text.
    pub text: String,
    /// The `HL7_ParticipationType` code, when the role is coded.
    pub code: Option<String>,
}

/// One care relationship as the page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The relationship's uid.
    pub uid: Option<String>,
    /// The carer's name, or how its read failed.
    pub carer: Part<String>,
    /// The carer's party class, as `PARTY_REF.type` names it.
    pub kind: String,
    /// The `care_role` element.
    pub role: Option<Role>,
    /// The first day of the period, `YYYY-MM-DD`.
    pub from: Option<String>,
    /// The last day of the period, `None` while it is open.
    pub until: Option<String>,
    /// How the carer holds it.
    pub path: Path,
    /// Where it stands on the day.
    pub state: State,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("kind", &self.kind)
            .field("path", &self.path)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// The versioned-object id a party reference names, the id the Demographic
/// API addresses.
#[must_use]
pub fn object_of(reference: &PartyRef) -> Option<String> {
    let value = match &reference.id {
        ObjectId::HierObjectId(id) => id.value(),
        ObjectId::ObjectVersionId(id) => id.value(),
        _ => return None,
    };
    value.split("::").next().map(str::to_owned)
}

/// The text of a text, coded or not.
fn text_of(text: &DvText) -> &str {
    match text {
        DvText::DvText(plain) => &plain.value,
        DvText::DvCodedText(coded) => &coded.value,
    }
}

/// The code of a coded text, `None` for plain text.
fn code_of(text: &DvText) -> Option<&str> {
    match text {
        DvText::DvCodedText(coded) => Some(coded.defining_code.code_string.as_str()),
        DvText::DvText(_) => None,
    }
}

/// The element of `details` whose name carries the code `code`.
fn element<'a>(details: Option<&'a ItemStructure>, code: &str) -> Option<&'a Element> {
    let Some(ItemStructure::ItemTree(tree)) = details else {
        return None;
    };
    tree.items.iter().flatten().find_map(|item| match item {
        Item::Element(element) if code_of(&element.name) == Some(code) => Some(&**element),
        _ => None,
    })
}

/// The day a `DV_DATE` value holds, its first ten characters.
fn day(value: &str) -> Option<Date> {
    value.get(..10).and_then(|day| day.parse().ok())
}

impl Row {
    /// The row of `relationship` on the day `on`, its carer named by
    /// `carer`.
    #[must_use]
    pub fn of(relationship: &PartyRelationship, carer: Part<String>, on: Date) -> Self {
        let role = element(relationship.details.as_ref(), "care_role").and_then(|element| {
            match element.value.as_deref()? {
                DataValue::DvText(text) => Some(Role {
                    text: text_of(text).to_owned(),
                    code: code_of(text).map(str::to_owned),
                }),
                _ => None,
            }
        });
        let validity = relationship.time_validity.as_deref();
        let from = validity
            .and_then(|validity| validity.lower.as_ref())
            .map(|date| date.value.clone());
        let until = validity
            .filter(|validity| !validity.upper_unbounded)
            .and_then(|validity| validity.upper.as_ref())
            .map(|date| date.value.clone());
        // NOTE: draft access control package, Care Relationships: time_validity bounds the care
        // in days, so a relationship is live on each day from its lower to its upper bound.
        let state = match (
            from.as_deref().and_then(day),
            until.as_deref().and_then(day),
        ) {
            (Some(start), _) if start > on => State::Planned,
            (_, Some(end)) if end < on => State::Ended,
            _ => State::Live,
        };
        let kind = relationship.target.r#type.clone();
        let path = match kind.as_str() {
            "GROUP" | "ORGANISATION" => Path::Team,
            _ => Path::Direct,
        };
        Self {
            uid: relationship.uid.as_ref().map(|uid| uid.value().to_owned()),
            carer,
            kind,
            role,
            from,
            until,
            path,
            state,
        }
    }
}

/// The name of `party`: the texts of its first identity, else its own name.
#[must_use]
pub fn carer_name(party: &Party) -> String {
    let (name, identities) = match party {
        Party::Person(actor) => (&actor.name, &actor.identities),
        Party::Organisation(actor) => (&actor.name, &actor.identities),
        Party::Group(actor) => (&actor.name, &actor.identities),
        Party::Agent(actor) => (&actor.name, &actor.identities),
        Party::Role(role) => (&role.name, &role.identities),
    };
    let words: Vec<&str> = match identities.first().map(|identity| &identity.details) {
        Some(ItemStructure::ItemTree(tree)) => tree
            .items
            .iter()
            .flatten()
            .filter_map(|item| match item {
                Item::Element(element) => match element.value.as_deref()? {
                    DataValue::DvText(text) => Some(text_of(text)),
                    _ => None,
                },
                Item::Cluster(_) => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    if words.is_empty() {
        text_of(name).to_owned()
    } else {
        words.join(" ")
    }
}
