// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's legal marks page props: the restriction register, the
//! objection to research processing, the access delays and the retention
//! facts, each object a mark covers named by its composition.

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;
use uuid::Uuid;

use crate::cdr::marks::{Anchored, Delays, DisposalHolds, Named, Objection, Restrictions};

/// Each composition of the record by its versioned object.
pub type Names = BTreeMap<Uuid, Named>;

/// What a mark covers: the whole record, or one object, by its name and
/// current version when the record's compositions list it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Covers {
    /// The whole EHR.
    Whole,
    /// One versioned object.
    #[serde(rename_all = "camelCase")]
    Object {
        /// The versioned object.
        vo_id: Uuid,
        /// Its composition's name, when the record lists it.
        name: Option<String>,
        /// Its current version's id, when the record lists it.
        uid: Option<String>,
        /// The start of its context, when the record lists it.
        start: Option<String>,
    },
}

impl fmt::Debug for Covers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Whole => "Whole",
            Self::Object { .. } => "Object",
        })
    }
}

impl Covers {
    /// What `vo_id` covers, named from the `listed` compositions.
    fn of(vo_id: Option<Uuid>, listed: &Names) -> Self {
        vo_id.map_or(Self::Whole, |vo_id| {
            let named = listed.get(&vo_id);
            Self::Object {
                vo_id,
                name: named.map(|named| named.name.clone()),
                uid: named.map(|named| named.uid.clone()),
                start: named.and_then(|named| named.start.clone()),
            }
        })
    }
}

/// One request of the restriction register.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestrictionRow {
    /// What it covers.
    pub covers: Covers,
    /// Its ground, `gdpr-18-1-a` to `-d` or `national`.
    pub ground: String,
    /// Whether a note was recorded with it. Its text stays on the server: it can
    /// hold what the person said in confidence.
    pub noted: bool,
    /// When it was placed.
    pub placed: String,
    /// When it was lifted.
    pub lifted: Option<String>,
}

impl fmt::Debug for RestrictionRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RestrictionRow")
            .field("ground", &self.ground)
            .finish_non_exhaustive()
    }
}

/// The restriction register as the page draws it, newest request first.
#[must_use]
pub fn restrictions(read: Restrictions, names: &Names) -> Vec<RestrictionRow> {
    read.restrictions
        .into_iter()
        .map(|row| RestrictionRow {
            covers: Covers::of(row.vo_id, names),
            ground: row.ground,
            noted: row.note.is_some(),
            placed: row.requested_at,
            lifted: row.lifted_at,
        })
        .collect()
}

/// The objection to research processing as the page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectionView {
    /// Whether an objection stands with no override.
    pub stands: bool,
    /// When the person objected.
    pub objected: Option<String>,
    /// The controller's public-interest override ground.
    pub overridden: Option<String>,
}

impl From<Objection> for ObjectionView {
    fn from(read: Objection) -> Self {
        Self {
            stands: read.objected,
            objected: read.objected_at,
            overridden: read.ground,
        }
    }
}

/// One hold of the access-delay register.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DelayRow {
    /// The held composition.
    pub covers: Covers,
    /// `category` or `professional`.
    pub basis: String,
    /// The professional's note.
    pub note: Option<String>,
    /// When the hold began.
    pub held: String,
    /// When the hold ends by itself.
    pub ends: String,
    /// Whether that moment has passed.
    pub ended: bool,
    /// When a professional released it.
    pub released: Option<String>,
}

impl fmt::Debug for DelayRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DelayRow")
            .field("basis", &self.basis)
            .finish_non_exhaustive()
    }
}

/// The access-delay register as the page draws it at `now`, newest hold
/// first.
#[must_use]
pub fn delays(read: Delays, names: &Names, now: jiff::Timestamp) -> Vec<DelayRow> {
    read.access_delays
        .into_iter()
        .map(|row| DelayRow {
            covers: Covers::of(Some(row.vo_id), names),
            basis: row.basis,
            note: row.note,
            held: row.withheld_at,
            // NOTE: an instant that does not read is not taken for a past one, so the hold keeps
            // its release.
            ended: row
                .withheld_until
                .parse::<jiff::Timestamp>()
                .is_ok_and(|ends| ends <= now),
            ends: row.withheld_until,
            released: row.released_at,
        })
        .collect()
}

/// The retention facts of the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Retention {
    /// The jurisdiction whose period applies, when an anchor is recorded.
    pub jurisdiction: Option<String>,
    /// The instant the period runs from.
    pub anchored: Option<String>,
    /// When an EHR-wide hold began.
    pub hold: Option<String>,
    /// The ground of the EHR-wide hold.
    pub hold_ground: Option<String>,
    /// How many objects are held from disposal.
    pub objects_held: usize,
}

/// The retention facts of `anchored` and `holds`.
#[must_use]
pub fn retention(anchored: Anchored, holds: &DisposalHolds) -> Retention {
    let anchor = anchored.anchor;
    Retention {
        jurisdiction: anchor.as_ref().map(|anchor| anchor.jurisdiction.clone()),
        anchored: anchor
            .as_ref()
            .and_then(|anchor| anchor.anchored_at.clone()),
        hold: anchor.as_ref().and_then(|anchor| anchor.hold_at.clone()),
        hold_ground: anchor.and_then(|anchor| anchor.hold_ground),
        objects_held: holds.holds.len(),
    }
}

/// The compositions the page names a mark by and the dialogs offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choices {
    /// The compositions, newest first.
    pub rows: Vec<Choice>,
    /// Whether the record may hold older ones the page did not read.
    pub capped: bool,
}

/// A composition a dialog offers.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    /// The versioned object.
    pub vo_id: Uuid,
    /// The composition's name.
    pub name: String,
    /// The start of its context.
    pub start: Option<String>,
}

impl fmt::Debug for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Choice")
            .field("vo_id", &self.vo_id)
            .finish_non_exhaustive()
    }
}

impl From<&Named> for Choice {
    fn from(named: &Named) -> Self {
        Self {
            vo_id: named.vo_id,
            name: named.name.clone(),
            start: named.start.clone(),
        }
    }
}
