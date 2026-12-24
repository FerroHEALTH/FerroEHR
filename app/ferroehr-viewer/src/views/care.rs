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
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use serde::Serialize;

use crate::cdr::care_edit::shown_days;
use crate::cdr::parties::{PartyKind, id_text, object_id};
use crate::views::composition::text;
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

impl Role {
    /// The role `value` says.
    #[must_use]
    pub fn of(value: &DvText) -> Self {
        Self {
            text: text(value).to_owned(),
            code: code_of(value).map(str::to_owned),
        }
    }
}

/// The days a relationship holds, and whether it does on a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// The first day.
    pub from: Option<String>,
    /// The last day, `None` while it is open.
    pub until: Option<String>,
    /// Whether it holds.
    pub state: State,
}

impl Span {
    /// The days of `relationship`, and its state on the day `on`.
    #[must_use]
    pub fn of(relationship: &PartyRelationship, on: Date) -> Self {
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
        // An excluded last day is the first one it no longer holds, as an ended relationship has.
        let closed = validity.is_some_and(|validity| !validity.upper_included);
        let state = match (
            from.as_deref().and_then(day),
            until.as_deref().and_then(day),
        ) {
            (Some(start), _) if start > on => State::Planned,
            (_, Some(end)) if end < on || (closed && end == on) => State::Ended,
            _ => State::Live,
        };
        Self { from, until, state }
    }
}

impl Row {
    /// The row of `relationship` on the day `on`, its carer named by
    /// `carer`.
    #[must_use]
    pub fn of(relationship: &PartyRelationship, carer: Part<String>, on: Date) -> Self {
        let role = element(relationship.details.as_ref(), "care_role").and_then(|element| {
            match element.value.as_deref()? {
                DataValue::DvText(value) => Some(Role::of(value)),
                _ => None,
            }
        });
        let Span { from, until, state } = Span::of(relationship, on);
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

/// One care relationship on its own page: the row of the list, and what the
/// form that changes it starts from.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    /// The row, as the list draws it.
    #[serde(flatten)]
    pub row: Row,
    /// The terminology of the care role's code.
    pub terminology: Option<String>,
    /// The carer's party.
    pub carer_uid: Option<String>,
    /// The provider's identifier: its issuer and its id.
    pub provider: Option<Provider>,
    /// The first day the form shows, `None` for a bound that is no whole day.
    pub from_day: Option<String>,
    /// The last day the form shows, `None` for a bound that is no whole day.
    pub until_day: Option<String>,
}

/// The organisation in whose care a relationship is, as it names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Provider {
    /// The issuer of the identifier.
    pub issuer: Option<String>,
    /// The identifier.
    pub id: String,
}

impl fmt::Debug for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Detail")
            .field("row", &self.row)
            .finish_non_exhaustive()
    }
}

impl Detail {
    /// The page's view of `relationship` on the day `on`, its carer named by
    /// `carer`.
    #[must_use]
    pub fn of(relationship: &PartyRelationship, carer: Part<String>, on: Date) -> Self {
        let details = relationship.details.as_ref();
        let terminology =
            element(details, "care_role").and_then(|element| match element.value.as_deref()? {
                DataValue::DvText(DvText::DvCodedText(role)) => {
                    Some(role.defining_code.terminology_id.value.clone())
                }
                _ => None,
            });
        let provider =
            element(details, "provider").and_then(|element| match element.value.as_deref()? {
                DataValue::DvIdentifier(provider) => Some(Provider {
                    issuer: provider.issuer.clone(),
                    id: provider.id.clone(),
                }),
                _ => None,
            });
        let (from, until) = shown_days(relationship);
        Self {
            row: Row::of(relationship, carer, on),
            terminology,
            carer_uid: PartyKind::of_class(&relationship.target.r#type)
                .map(|_kind| object_id(id_text(&relationship.target.id)).to_owned()),
            provider,
            from_day: from.map(|day| day.to_string()),
            until_day: until.map(|day| day.to_string()),
        }
    }
}
