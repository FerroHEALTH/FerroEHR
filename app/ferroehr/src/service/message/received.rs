// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A received `EXTRACT`, whose drafts may lack mandatory values.
//!
//! RM common master06 §Copying: "the `ORIGINAL_VERSION` instance is never
//! modified", and §Incomplete Content: in the `incomplete` state "mandatory
//! attributes may be absent". The typed `EXTRACT` cannot hold such a version, so
//! what it lacks is stood in for while the extract is read, and the version is
//! imported as it was received. No openEHR spec governs that: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use openehr_its::json::JsonParseError;
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;
use openehr_rm::v1_2::validate::incomplete::{completed, name_classes};
use serde_json::Value;

use crate::versioning::lifecycle::state;

/// An `EXTRACT` to import.
#[derive(Clone)]
pub struct Received {
    /// The extract as typed RM, with a stand-in for each value a draft lacks.
    extract: Extract,
    /// Its canonical value, each draft as it was received.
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
    /// Reads an extract whose versions in a state that lets them may lack
    /// mandatory values. What is stated wrong in one is refused, as in every
    /// other version.
    ///
    /// # Errors
    /// The refusal of the strict canonical reader.
    pub fn with_drafts(mut received: Value) -> Result<Self, JsonParseError> {
        let mut drafts = Vec::new();
        for (at, class) in drafts_of(&received) {
            let Some(data) = received.pointer_mut(&at) else {
                continue;
            };
            name_classes(data, &class);
            let whole = completed(&class, data);
            drafts.push((at, std::mem::replace(data, whole)));
        }
        let _sender = openehr_base::omission::from_sender();
        let mut read = Self::from(openehr_its::json::from_canonical_value::<Extract>(
            &received,
        )?);
        for (at, draft) in drafts {
            if let Some(data) = read.canonical.pointer_mut(&at) {
                *data = draft;
            }
        }
        Ok(read)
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

/// The JSON pointer and the RM class of the `data` of each version of `extract`
/// whose lifecycle state lets it lack mandatory values.
fn drafts_of(extract: &Value) -> Vec<(String, String)> {
    let listed = |holder: &Value, member: &str| {
        let list = holder.get(member).and_then(Value::as_array);
        list.map_or(0, Vec::len)
    };
    let mut found = Vec::new();
    for chapter in 0..listed(extract, "chapters") {
        let chapter = format!("/chapters/{chapter}");
        let items = extract.pointer(&chapter).map_or(0, |c| listed(c, "items"));
        for item in 0..items {
            let wrapper = format!("{chapter}/items/{item}/item");
            let Some(held) = extract.pointer(&wrapper) else {
                continue;
            };
            for version in 0..listed(held, "versions") {
                let version = format!("{wrapper}/versions/{version}");
                let text = |member: &str| {
                    let at = format!("{version}/{member}");
                    extract.pointer(&at).and_then(Value::as_str)
                };
                let draft = text("lifecycle_state/defining_code/code_string")
                    .is_some_and(state::may_lack_values);
                let class = text("data/_type").or_else(|| {
                    let wrapper = held.get("_type").and_then(Value::as_str)?;
                    wrapper.strip_prefix("X_VERSIONED_")
                });
                if let Some(class) = class.filter(|_| draft) {
                    found.push((format!("{version}/data"), class.to_owned()));
                }
            }
        }
    }
    found
}
