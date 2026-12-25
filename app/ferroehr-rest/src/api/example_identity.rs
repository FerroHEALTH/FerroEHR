// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identifiers of the example resources the served document shows, in the
//! form the server mints them. No specification governs an example: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 8): genuinely open operational JSON (OpenAPI \
              schema literals)"
)]

use serde_json::{Value, json};

/// Returns `resource` as the server stores it in version `trunk` of `object`,
/// its `uid` behind its `_type`.
pub(crate) fn stored(resource: Value, object: &str, trunk: u32) -> Value {
    match resource {
        Value::Object(members) => {
            let uid = ("uid".to_owned(), version_id(object, trunk));
            let mut members = members.into_iter();
            members
                .next()
                .into_iter()
                .chain([uid])
                .chain(members)
                .collect()
        }
        other => other,
    }
}

/// Returns the `HIER_OBJECT_ID` of `object`.
pub(crate) fn object_id(object: &str) -> Value {
    json!({ "_type": "HIER_OBJECT_ID", "value": object })
}

/// Returns the `OBJECT_VERSION_ID` of version `trunk` of `object`.
pub(crate) fn version_id(object: &str, trunk: u32) -> Value {
    json!({
        "_type": "OBJECT_VERSION_ID",
        "value": format!("{object}::openEHRSys.example.com::{trunk}")
    })
}
