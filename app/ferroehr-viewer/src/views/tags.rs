// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's tags page props: every item tag with the object it is on, and
//! the objects a new tag may be set on.
//!
//! An `ITEM_TAG` names its target by uid alone (RM 1.2.0 common,
//! `ITEM_TAG.target`), so the page tells a composition from the status and
//! the directory by the record's own references and names a composition
//! from the record's composition list.

use std::collections::BTreeMap;
use std::fmt;

use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::object_ref::ObjectRef;
use openehr_rm::v1_2::common::tags::item_tag::ItemTag;
use openehr_rm::v1_2::ehr::ehr::Ehr;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::tags::Named;

/// What a tag is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A composition.
    Composition,
    /// The `EHR_STATUS`.
    EhrStatus,
    /// The directory, a `FOLDER`.
    Directory,
    /// An object the record's references do not name.
    Unknown,
}

/// One item tag as the page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// `key`.
    pub key: String,
    /// `value`.
    pub value: Option<String>,
    /// `target_path`, the part of the object the tag is on.
    pub path: Option<String>,
    /// What the tag is on.
    pub on: Kind,
    /// The composition's name, for a tag on a composition.
    pub name: Option<String>,
    /// The version number, for a tag on one version and not on the
    /// versioned object.
    pub number: Option<u32>,
    /// `target`, the uid a removal names.
    pub target: String,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("on", &self.on)
            .field("number", &self.number)
            .finish_non_exhaustive()
    }
}

/// An object a new tag may be set on.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    /// A composition or the status.
    pub on: Kind,
    /// The versioned object's uid, the target a new tag is set on.
    pub uid: String,
    /// The composition's name.
    pub name: Option<String>,
    /// The start of the composition's context.
    pub start: Option<String>,
}

impl fmt::Debug for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Choice")
            .field("on", &self.on)
            .field("uid", &self.uid)
            .finish_non_exhaustive()
    }
}

/// The versioned object a plain reference names by a uid or a version id.
#[must_use]
pub fn object_of(reference: &ObjectRef) -> Option<Uuid> {
    let ObjectRef::ObjectRef(reference) = reference else {
        return None;
    };
    let value = match &reference.id {
        ObjectId::HierObjectId(id) => id.value(),
        ObjectId::ObjectVersionId(id) => id.value(),
        _ => return None,
    };
    value.split("::").next()?.parse().ok()
}

/// The record's own objects: its status and its directory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Objects {
    /// The versioned object of the `EHR_STATUS`.
    pub status: Option<Uuid>,
    /// The versioned object of the directory.
    pub directory: Option<Uuid>,
}

impl From<&Ehr> for Objects {
    fn from(ehr: &Ehr) -> Self {
        Self {
            status: object_of(&ehr.ehr_status),
            directory: ehr.directory.as_deref().and_then(object_of),
        }
    }
}

impl Row {
    /// The row of `tag`, its object named from `names` and `objects`.
    #[must_use]
    pub fn of(tag: &ItemTag, names: &BTreeMap<Uuid, Named>, objects: Objects) -> Self {
        let target = tag.target().value().to_owned();
        // NOTE: RM 1.2.0 common, ITEM_TAG.target: a tag is on a versioned object (a uid) or
        // on one version of it (an OBJECT_VERSION_ID, which carries the version's number).
        let (object, number) = match target.parse::<VersionUid>() {
            Ok(version) => (Some(version.object()), version.number()),
            Err(_) => (target.parse::<Uuid>().ok(), None),
        };
        let composition = object.and_then(|object| names.get(&object));
        let on = match object {
            _ if composition.is_some() => Kind::Composition,
            Some(object) if objects.status == Some(object) => Kind::EhrStatus,
            Some(object) if objects.directory == Some(object) => Kind::Directory,
            _ => Kind::Unknown,
        };
        Self {
            key: tag.key().to_owned(),
            value: tag.value().map(str::to_owned),
            path: tag.target_path().map(str::to_owned),
            on,
            name: composition.map(|named| named.name.clone()),
            number,
            target,
        }
    }
}

/// The objects a new tag may be set on: the status first, then each
/// composition, newest first.
#[must_use]
pub fn choices(names: &[(Uuid, Named)], objects: Objects) -> Vec<Choice> {
    objects
        .status
        .map(|status| Choice {
            on: Kind::EhrStatus,
            uid: status.to_string(),
            name: None,
            start: None,
        })
        .into_iter()
        .chain(names.iter().map(|(object, named)| Choice {
            on: Kind::Composition,
            uid: object.to_string(),
            name: Some(named.name.clone()),
            start: named.start.clone(),
        }))
        .collect()
}
