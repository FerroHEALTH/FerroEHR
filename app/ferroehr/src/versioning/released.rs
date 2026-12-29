// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which RM release a COMPOSITION belongs to.
//!
//! RM 1.2.0 retyped `GENERIC_ENTRY.data` from `ITEM_TREE` to `ITEM` (RM
//! integration, SPECRM-18), so a COMPOSITION of RM 1.1.0 may have no form in the
//! current classes. [`ReleasedComposition`] reads it, and it is carried as its
//! canonical value. Every door asks here: what the released generation reads
//! ([`ReleasedComposition`]), whether it alone does ([`only_released`]), and which
//! class an object that names none has ([`name_classes`]).

use openehr_its::xml::runtime::{FromXml, StartTag, XmlError, XmlReader};
use openehr_rm::v1_1::composition::composition::Composition;
use openehr_rm::v1_1::composition::content::content_item::ContentItem;
use openehr_rm::{v1_1, v1_2};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::config::profile::SpecProfile;
use crate::versioning::Kind;

/// A COMPOSITION of the released RM generation, read strictly.
///
/// The BMM file of RM 1.1.0 gives `CONTENT_ITEM` the classes `CITATION` and
/// `VIEW_SECTION`, which no text of that release defines (RM 1.1.0 ehr, the
/// composition and content packages), so a document that holds one is refused.
pub struct ReleasedComposition(Composition);

/// Names the type alone: the content is clinical.
impl std::fmt::Debug for ReleasedComposition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ReleasedComposition(..)")
    }
}

impl ReleasedComposition {
    /// The typed RM.
    pub(crate) fn rm(&self) -> &Composition {
        &self.0
    }

    /// The composition `rm`, or what it holds that its release does not define.
    fn defined(rm: Composition) -> Result<Self, String> {
        match rm.content.as_ref().and_then(|items| undefined(items)) {
            Some(class) => Err(format!(
                "`content` holds a {class}, which RM 1.1.0 does not define"
            )),
            None => Ok(Self(rm)),
        }
    }
}

/// The first class among `items`, at any depth, that the text of RM 1.1.0 does not
/// define.
fn undefined(items: &[ContentItem]) -> Option<&'static str> {
    items.iter().find_map(|item| match item {
        ContentItem::Citation(_) => Some("CITATION"),
        ContentItem::ViewSection(_) => Some("VIEW_SECTION"),
        ContentItem::Section(section) => section.items.as_ref().and_then(|held| undefined(held)),
        ContentItem::Action(_)
        | ContentItem::AdminEntry(_)
        | ContentItem::Evaluation(_)
        | ContentItem::GenericEntry(_)
        | ContentItem::Instruction(_)
        | ContentItem::Observation(_) => None,
    })
}

impl<'de> Deserialize<'de> for ReleasedComposition {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::defined(Composition::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

impl Serialize for ReleasedComposition {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl FromXml for ReleasedComposition {
    fn from_xml(reader: &mut XmlReader, start: &StartTag) -> Result<Self, XmlError> {
        Self::defined(Composition::from_xml(reader, start)?).map_err(XmlError::Parse)
    }
}

/// The COMPOSITION `data` as the released RM generation reads it, when the
/// current one does not: each value a draft lacks has a stand-in there.
pub(crate) fn only_released(data: &Value, incomplete: bool) -> Option<ReleasedComposition> {
    let kind = Kind::Composition;
    if !incomplete {
        // NOTE: the absence is the answer: what the released reader refuses is no content of it.
        return openehr_its::json::from_canonical_value::<ReleasedComposition>(data)
            .ok()
            .filter(|_| !crate::versioning::body::reads(kind, data));
    }
    let current = v1_2::validate::incomplete::completed(kind.as_str(), data);
    let released = v1_1::validate::incomplete::completed(kind.as_str(), data);
    openehr_its::json::from_canonical_value::<ReleasedComposition>(&released)
        .ok()
        .filter(|_| !crate::versioning::body::reads(kind, &current))
}

/// Gives each object of `data`, content of `kind`, that names no class the one the
/// release of `profile` declares there, since the store finds an object by its class.
///
/// ITS-REST overview, Resources, JSON Format: `_type` may be left out where the
/// declared class is concrete and the object is of it.
pub(crate) fn name_classes(profile: SpecProfile, kind: Kind, data: &mut Value) {
    match profile {
        SpecProfile::Stable => v1_1::validate::incomplete::name_classes(data, kind.as_str()),
        SpecProfile::Development => v1_2::validate::incomplete::name_classes(data, kind.as_str()),
    }
}
