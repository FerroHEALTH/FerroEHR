// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A received `EXTRACT`, whose COMPOSITIONs may be of two RM generations.
//!
//! RM common master06 §The Copy Operation: "the `ORIGINAL_VERSION` instance is
//! never modified", and the unit of copying is one such version. RM 1.2.0
//! retyped `GENERIC_ENTRY.data` (RM integration, SPECRM-18), so the typed
//! `EXTRACT` cannot hold a COMPOSITION that only RM 1.1.0 defines. That one is
//! kept beside it as it was received, and the rest of the extract stands.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use openehr_its::xml::runtime::{ToXml as _, XmlAny, XmlAnyNode, XmlWriter, from_xml};
use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use serde_json::Value;

use crate::config::profile::SpecProfile;
use crate::versioning::Kind;
use crate::versioning::lifecycle::state;
use crate::versioning::released::{ReleasedComposition, name_classes, only_released};

/// An `EXTRACT` to import.
#[derive(Clone)]
pub struct Received {
    /// The extract as typed RM, without the content only RM 1.1.0 defines.
    extract: Extract,
    /// Its canonical value, that content included.
    canonical: Value,
}

/// Names the type alone: the content is clinical.
impl std::fmt::Debug for Received {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Received(..)")
    }
}

impl From<Extract> for Received {
    fn from(extract: Extract) -> Self {
        let canonical = openehr_its::json::to_canonical_value(&extract);
        Self { extract, canonical }
    }
}

impl Received {
    /// Reads an extract that holds COMPOSITIONs only the released RM generation
    /// defines; `None` when it holds none, or is no `EXTRACT` without them.
    #[must_use]
    pub fn with_released(mut received: Value) -> Option<Self> {
        let released: Vec<(String, Value)> = version_data(&received)
            .into_iter()
            .filter_map(|(at, incomplete)| {
                only_released(received.pointer(&at)?, incomplete)?;
                let mut data = received.pointer_mut(&at).map(Value::take)?;
                name_classes(SpecProfile::Stable, Kind::Composition, &mut data);
                Some((at, data))
            })
            .collect();
        let _sender = openehr_base::omission::from_sender();
        // NOTE: the absence is the answer: the caller holds the refusal of the whole extract.
        let extract = openehr_its::json::from_canonical_value(&received).ok()?;
        Self::beside(extract, released)
    }

    /// Reads the XML of an extract as [`Self::with_released`] reads its JSON value;
    /// each COMPOSITION is read by the classes that define it, so one extract may
    /// hold both forms.
    #[must_use]
    pub fn with_released_xml(received: &str) -> Option<Self> {
        let _sender = openehr_base::omission::from_sender();
        // NOTE: the absence is the answer: the caller holds the refusal of the whole extract.
        let mut document: XmlAny = from_xml(received).ok()?;
        let mut released = Vec::new();
        for (chapter, held) in named(&mut document, "chapters") {
            for (item, held) in named(held, "items") {
                let wrappers = named(held, "item")
                    .filter(|(_, held)| held.xsi_type() == Some("X_VERSIONED_COMPOSITION"));
                for (version, held) in wrappers.flat_map(|(_, held)| named(held, "versions")) {
                    if let Some(data) = take_released(held) {
                        let at =
                            format!("/chapters/{chapter}/items/{item}/item/versions/{version}");
                        released.push((format!("{at}/data"), data));
                    }
                }
            }
        }
        Self::beside(from_xml(&written(&document)?).ok()?, released)
    }

    /// The `extract` with the content taken out of it put back at its pointers;
    /// `None` when nothing was taken out.
    fn beside(extract: Extract, released: Vec<(String, Value)>) -> Option<Self> {
        if released.is_empty() {
            return None;
        }
        let mut read = Self::from(extract);
        for (at, data) in released {
            let version = read.canonical.pointer_mut(at.strip_suffix("/data")?)?;
            version.as_object_mut()?.insert("data".to_owned(), data);
        }
        Some(read)
    }

    /// The extract as typed RM, for what stands outside its versions.
    pub(super) fn extract(&self) -> &Extract {
        &self.extract
    }

    /// The extract's canonical value, which the import reads the versions from.
    pub(super) fn canonical(&self) -> &Value {
        &self.canonical
    }
}

/// The child elements of `held` named `name`, each with its place among them.
fn named<'a>(
    held: &'a mut XmlAny,
    name: &'static str,
) -> impl Iterator<Item = (usize, &'a mut XmlAny)> {
    let children = held.content_mut().iter_mut();
    children
        .filter_map(move |node| match node {
            XmlAnyNode::Element(tag, child) if tag == name => Some(child),
            _ => None,
        })
        .enumerate()
}

/// Takes the `data` out of a `version` that only the released RM generation reads.
fn take_released(version: &mut XmlAny) -> Option<Value> {
    let content = version.content_mut();
    let at = content
        .iter()
        .position(|node| matches!(node, XmlAnyNode::Element(tag, _) if tag == "data"))?;
    let XmlAnyNode::Element(_, data) = content.get(at)? else {
        return None;
    };
    let data = written(data)?;
    if from_xml::<Composition>(&data).is_ok() {
        return None;
    }
    // NOTE: the absence is the answer: what no generation reads stays, and refuses the extract.
    let released = from_xml::<ReleasedComposition>(&data).ok()?;
    content.remove(at);
    Some(openehr_its::json::to_canonical_value(&released))
}

/// The element `held` as a document of its own.
fn written(held: &XmlAny) -> Option<String> {
    let mut writer = XmlWriter::new();
    held.write_xml(&mut writer, "held", None).ok()?;
    writer.into_string().ok()
}

/// The JSON pointer to the `data` of each COMPOSITION version of `extract`, and
/// whether its lifecycle state lets it lack mandatory values.
fn version_data(extract: &Value) -> Vec<(String, bool)> {
    let listed = |holder: Option<&Value>, member: &str| {
        let list = holder.and_then(|h| h.get(member)).and_then(Value::as_array);
        list.map_or(0, Vec::len)
    };
    let mut found = Vec::new();
    for chapter in 0..listed(Some(extract), "chapters") {
        let chapter = format!("/chapters/{chapter}");
        for item in 0..listed(extract.pointer(&chapter), "items") {
            let wrapper = format!("{chapter}/items/{item}/item");
            let held = extract.pointer(&wrapper);
            let class = held.and_then(|h| h.get("_type")).and_then(Value::as_str);
            if class != Some("X_VERSIONED_COMPOSITION") {
                continue;
            }
            for version in 0..listed(held, "versions") {
                let version = format!("{wrapper}/versions/{version}");
                let incomplete = extract
                    .pointer(&format!(
                        "{version}/lifecycle_state/defining_code/code_string"
                    ))
                    .and_then(Value::as_str)
                    .is_some_and(state::may_lack_values);
                found.push((format!("{version}/data"), incomplete));
            }
        }
    }
    found
}
