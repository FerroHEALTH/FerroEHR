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

use crate::cdr::care::Care;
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
    /// Its period ended before the day, and the grace the access policy adds
    /// still gives access.
    Grace,
    /// Its period holds no day the CDR can tell, so it gives access on none.
    Unreadable,
    /// It is stored as one the access policy does not count.
    Uncounted,
}

/// How long the access policy lets access outlast a care relationship.
#[derive(Debug, Clone, Copy)]
pub enum Outlasts {
    /// The time it adds, `None` when it adds none.
    By(Option<jiff::Span>),
    /// The policy was not read, so nobody can say here.
    Unread,
}

/// The day relationships are judged on, and the policy they are judged by.
#[derive(Debug, Clone, Copy)]
pub struct Judged {
    /// The day.
    pub on: Date,
    /// How long access outlasts an end.
    pub outlasts: Outlasts,
}

impl Judged {
    /// Where `care` stands, and the last day of its grace when it is in one.
    #[must_use]
    pub fn stands(&self, care: &Care) -> (State, Option<Date>) {
        let span = Span::of(&care.relationship, self.on);
        if !care.counts {
            return (State::Uncounted, None);
        }
        let Outlasts::By(Some(grace)) = self.outlasts else {
            return (span.state, None);
        };
        // NOTE: `CareOf::live_on` of the CDR: access holds while the day is before the end and
        // the grace added to it, so the day before that sum is the last one.
        match span
            .closes
            .and_then(|closes| closes.checked_add(grace).ok())
        {
            Some(end) if span.state == State::Ended && self.on < end => {
                (State::Grace, end.yesterday().ok())
            }
            _ => (span.state, None),
        }
    }

    /// Whether `care` may give access after its end without this page knowing,
    /// since the policy was not read.
    #[must_use]
    pub fn unsure(&self, care: &Care) -> bool {
        matches!(self.outlasts, Outlasts::Unread) && self.stands(care).0 == State::Ended
    }
}

/// An identifier with who issued it (RM 1.2.0 `data_types`, `DV_IDENTIFIER`).
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Identified {
    /// The issuer of the identifier.
    pub issuer: Option<String>,
    /// The identifier.
    pub id: String,
}

impl fmt::Debug for Identified {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identified").finish_non_exhaustive()
    }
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
    /// The last day of its grace, when it is in one.
    pub access_until: Option<String>,
    /// The episode of care it reaches alone, the whole record when `None`.
    pub episode: Option<Identified>,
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

/// The identifier the element of `details` named by `code` holds.
fn identifier(details: Option<&ItemStructure>, code: &str) -> Option<Identified> {
    match element(details, code)?.value.as_deref()? {
        DataValue::DvIdentifier(held) => Some(Identified {
            issuer: held.issuer.clone(),
            id: held.id.clone(),
        }),
        _ => None,
    }
}

/// The day the `DV_DATE` `value` stands for at a bound, `None` for text that
/// is no date.
// NOTE: `party.binding_date` of the CDR (RM 1.2.0 data_types, DV_DATE): a date reduced to its
// month or year is its first day at a lower bound and its last at an upper one.
fn bound(value: &str, last: bool) -> Option<Date> {
    let digits = value.replace('-', "");
    if !matches!(digits.len(), 4 | 6 | 8) || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let part =
        |range: std::ops::Range<usize>| digits.get(range).map_or(Some(1), |part| part.parse().ok());
    let first = Date::new(digits.get(..4)?.parse().ok()?, part(4..6)?, part(6..8)?).ok()?;
    Some(match digits.len() {
        4 if last => first.last_of_year(),
        6 if last => first.last_of_month(),
        _ => first,
    })
}

/// `day` itself, or the day after it when its bound leaves it out.
fn after(day: Date, out: bool) -> Date {
    if out {
        day.tomorrow().unwrap_or(day)
    } else {
        day
    }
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

/// The days a relationship holds as they are stored, and whether it does on a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// The first day.
    pub from: Option<String>,
    /// The last day, `None` while it is open.
    pub until: Option<String>,
    /// The first day it no longer holds, `None` while it is open and for one that
    /// held no day.
    pub closes: Option<Date>,
    /// Whether it holds.
    pub state: State,
}

impl Span {
    /// The days of `relationship`, and its state on the day `on`.
    #[must_use]
    pub fn of(relationship: &PartyRelationship, on: Date) -> Self {
        let validity = relationship.time_validity.as_deref();
        let from = validity
            .filter(|validity| !validity.lower_unbounded)
            .and_then(|validity| validity.lower.as_ref())
            .map(|date| date.value.clone());
        let until = validity
            .filter(|validity| !validity.upper_unbounded)
            .and_then(|validity| validity.upper.as_ref())
            .map(|date| date.value.clone());
        // NOTE: draft access control package, Care Relationships: time_validity bounds the care
        // in days, so a relationship is live on each day from its lower to its upper bound.
        // An excluded last day is the first one it no longer holds, as an ended relationship has.
        let opens = from.as_deref().map(|day| bound(day, false));
        let closes = until.as_deref().map(|day| bound(day, true));
        if opens == Some(None) || closes == Some(None) {
            return Self {
                from,
                until,
                closes: None,
                state: State::Unreadable,
            };
        }
        let opens = opens
            .flatten()
            .map(|day| after(day, validity.is_some_and(|held| !held.lower_included)));
        let closes = closes
            .flatten()
            .map(|day| after(day, validity.is_some_and(|held| held.upper_included)));
        // One that ended on the day it began holds no day, so no grace follows it either.
        let none = opens.is_some() && opens == closes;
        let state = match (opens, closes) {
            (Some(day), _) if none && day <= on => State::Ended,
            (Some(opens), Some(closes)) if opens >= closes => State::Unreadable,
            (Some(opens), _) if opens > on => State::Planned,
            (_, Some(closes)) if closes <= on => State::Ended,
            _ => State::Live,
        };
        Self {
            from,
            until,
            closes: closes.filter(|_| !none),
            state,
        }
    }
}

impl Row {
    /// The row of `care` as it is `judged`, its carer named by `carer`.
    #[must_use]
    pub fn of(care: &Care, carer: Part<String>, judged: &Judged) -> Self {
        let relationship = &care.relationship;
        let role = element(relationship.details.as_ref(), "care_role").and_then(|element| {
            match element.value.as_deref()? {
                DataValue::DvText(value) => Some(Role::of(value)),
                _ => None,
            }
        });
        let Span { from, until, .. } = Span::of(relationship, judged.on);
        let (state, access_until) = judged.stands(care);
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
            access_until: access_until.map(|day| day.to_string()),
            episode: identifier(relationship.details.as_ref(), "episode"),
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
    pub provider: Option<Identified>,
    /// The first day the form shows, `None` for a bound that is no whole day.
    pub from_day: Option<String>,
    /// The last day the form shows, `None` for a bound that is no whole day.
    pub until_day: Option<String>,
}

impl fmt::Debug for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Detail")
            .field("row", &self.row)
            .finish_non_exhaustive()
    }
}

impl Detail {
    /// The page's view of `care` as it is `judged`, its carer named by
    /// `carer`.
    #[must_use]
    pub fn of(care: &Care, carer: Part<String>, judged: &Judged) -> Self {
        let relationship = &care.relationship;
        let details = relationship.details.as_ref();
        let terminology =
            element(details, "care_role").and_then(|element| match element.value.as_deref()? {
                DataValue::DvText(DvText::DvCodedText(role)) => {
                    Some(role.defining_code.terminology_id.value.clone())
                }
                _ => None,
            });
        let (from, until) = shown_days(relationship);
        Self {
            row: Row::of(care, carer, judged),
            terminology,
            carer_uid: PartyKind::of_class(&relationship.target.r#type)
                .map(|_kind| object_id(id_text(&relationship.target.id)).to_owned()),
            provider: identifier(details, "provider"),
            from_day: from.map(|day| day.to_string()),
            until_day: until.map(|day| day.to_string()),
        }
    }
}
