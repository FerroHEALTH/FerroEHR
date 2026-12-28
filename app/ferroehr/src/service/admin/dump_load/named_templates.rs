// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template the rows of an archived version name once they are loaded. No
//! openEHR spec governs the archive or the column: our own design.

use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::storage::dump_repo::VersionRecord;
use crate::storage::template_repo;
use crate::versioning::{Kind, stated};

/// The template the rows of an archived version name: the one it was committed
/// against, or the one its content states where the archive names none, which the
/// import of an earlier release candidate left out.
pub(super) fn named_template(version: &VersionRecord) -> Option<&str> {
    version.template_id.as_deref().or_else(|| {
        Kind::from_type(&version.kind).and_then(|kind| stated::named_by(kind, &version.body))
    })
}

/// Keeps the template names the copied versions of one EHR state, held here or
/// not, and holds every version committed in the archived system to a template
/// this server provisions.
///
/// # Errors
/// [`ServiceError::Conflict`] naming a template this server does not hold, and
/// what [`stated::keep_names`] refuses.
pub(super) async fn keep_templates(
    tx: &mut PgConnection,
    versions: &[VersionRecord],
) -> Result<(), ServiceError> {
    let (committed, copied): (Vec<_>, Vec<_>) = versions
        .iter()
        .partition(|v| v.template_id.is_some() && v.wrapped_original.is_none());
    let committed = committed.into_iter().filter_map(named_template).collect();
    if let Some(absent) = template_repo::first_unprovisioned(tx, &committed).await? {
        return Err(ServiceError::conflict(format!(
            "a version was committed against template '{absent}', which this server does not \
             hold; upload the template first"
        )));
    }
    let copied = copied.into_iter().filter_map(named_template).collect();
    stated::keep_names(tx, &copied).await
}
