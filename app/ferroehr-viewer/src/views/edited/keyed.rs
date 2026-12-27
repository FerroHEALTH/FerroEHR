// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The copy of a stored composition whose values FLAT writes under the keys
//! the form reads.
//!
//! FLAT embeds a value whole as `|raw` when a part of it has no key of its
//! own (Simplified Formats `master04`, "Raw canonical JSON"), and then no input
//! holds it. The parts left out here stay in the stored composition, and a
//! field names those that go with a change of its value.

use openehr_its::json::{from_canonical_value, to_canonical_value};
use openehr_rm::prelude::Composition;
use serde_json::Value;

use crate::cdr::carried::CarryError;

/// `composition` without the parts of a text
/// and of a symbol that Simplified Formats `master05` has no key for.
///
/// # Errors
/// Returns [`CarryError::Shape`] when what is left is no composition.
pub(super) fn keyed(composition: &Composition) -> Result<Composition, CarryError> {
    let mut copy = to_canonical_value(composition);
    leave_out(&mut copy);
    from_canonical_value(&copy).map_err(CarryError::Shape)
}

/// Takes those parts out of `value` and everything below it.
fn leave_out(value: &mut Value) {
    match value {
        Value::Object(members) => {
            match members.get("_type").and_then(Value::as_str) {
                Some("DV_TEXT" | "DV_CODED_TEXT") => {
                    members.remove("hyperlink");
                }
                Some("DV_ORDINAL" | "DV_SCALE") => {
                    if let Some(Value::Object(symbol)) = members.get_mut("symbol") {
                        symbol.retain(|name, _| {
                            matches!(name.as_str(), "_type" | "value" | "defining_code")
                        });
                        if let Some(Value::Object(code)) = symbol.get_mut("defining_code") {
                            code.remove("preferred_term");
                        }
                    }
                }
                _ => {}
            }
            members.values_mut().for_each(leave_out);
        }
        Value::Array(entries) => entries.iter_mut().for_each(leave_out),
        _ => {}
    }
}
