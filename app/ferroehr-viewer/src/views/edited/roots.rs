// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a finished composition states of its entries and a draft may leave
//! out: the `archetype_details` of each (RM ehr `entry.adoc`, invariant
//! `Is_archetype_root`).
//!
//! No field asks it, and the entry says it already: at an archetype root the
//! `archetype_node_id` is the archetype's id (RM common `locatable.adoc`), and
//! an entry follows the release its composition names. Taking the release from
//! the composition is our own design.

use openehr_its::json::{JsonParseError, from_canonical_value, to_canonical_value};
use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::model::is_a;
use openehr_rm::v1_2::paths::archetype_node_id_is_term_code;
use serde_json::{Value, json};

/// `composition` with the `archetype_details` of each entry that has none.
///
/// # Errors
/// Returns the reader's refusal when the result is no composition.
pub(super) fn stated(composition: Composition) -> Result<Composition, JsonParseError> {
    let mut tree = to_canonical_value(&composition);
    let release = tree
        .pointer("/archetype_details/rm_version")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match release {
        Some(release) if state(&mut tree, &release) => from_canonical_value(&tree),
        _ => Ok(composition),
    }
}

/// States the archetype of each entry of `tree` that states none, and whether
/// there was one.
fn state(tree: &mut Value, release: &str) -> bool {
    match tree {
        Value::Object(members) => {
            let mut changed = false;
            let text = |name: &str| members.get(name).and_then(Value::as_str);
            let archetype = text("archetype_node_id")
                .filter(|_| text("_type").is_some_and(|class| is_a(class, "ENTRY")))
                .filter(|id| !archetype_node_id_is_term_code(id))
                .filter(|_| !members.contains_key("archetype_details"))
                .map(str::to_owned);
            if let Some(archetype) = archetype {
                let details = json!({
                    "_type": "ARCHETYPED",
                    "archetype_id": {"_type": "ARCHETYPE_ID", "value": archetype},
                    "rm_version": release,
                });
                members.insert(String::from("archetype_details"), details);
                changed = true;
            }
            for below in members.values_mut() {
                changed |= state(below, release);
            }
            changed
        }
        Value::Array(entries) => {
            let mut changed = false;
            for below in entries {
                changed |= state(below, release);
            }
            changed
        }
        _ => false,
    }
}
