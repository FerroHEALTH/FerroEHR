// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template a copied COMPOSITION states (RM common `ARCHETYPED.template_id`).
//!
//! Its rows name it whether this server holds the template or not, since an access
//! rule on a template, a query and an update compare that name. No openEHR spec
//! governs the column: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use std::collections::BTreeSet;

use serde_json::Value;
use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::storage::template_repo::{MAX_STATED_BYTES, name_stated_templates};
use crate::versioning::Kind;

/// The template id the root `archetype_details` of the canonical `data` names.
pub(crate) fn stated_template(data: &Value) -> Option<&str> {
    data.pointer("/archetype_details/template_id/value")
        .and_then(Value::as_str)
}

/// The template a version of `kind` with the content `data` names in its rows:
/// the one a COMPOSITION states, and none for any other kind.
pub(crate) fn named_by(kind: Kind, data: &Value) -> Option<&str> {
    if kind == Kind::Composition {
        stated_template(data)
    } else {
        None
    }
}

/// Keeps `names`, which copied compositions state, so their rows can name them.
///
/// # Errors
/// [`ServiceError::BadRequest`] for a name longer than the store keeps, since no
/// access rule could be compared with it; the storage error of the write.
pub(crate) async fn keep_names(
    tx: &mut PgConnection,
    names: &BTreeSet<&str>,
) -> Result<(), ServiceError> {
    if names.iter().any(|name| name.len() > MAX_STATED_BYTES) {
        return Err(ServiceError::precondition(format!(
            "a COMPOSITION states an archetype_details.template_id longer than \
             {MAX_STATED_BYTES} bytes"
        )));
    }
    Ok(name_stated_templates(tx, names).await?)
}
