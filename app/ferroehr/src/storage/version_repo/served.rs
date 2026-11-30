// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the versions an AQL statement served carried, for the access record.
//!
//! The distinct origins (EHDS Annex II 3.2(e), #3212) and the distinct
//! template and root-archetype ids per EHR the category classification reads
//! (Annex II 3.2(c), #3621), read in the statement that served them (#6839).
//!
//! The AQL emitter wraps its statement as `q` and selects these facts on the
//! first served row (`crate::aql::sql`); this module names their columns and
//! decodes them. No openEHR spec governs the SQL: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the origin set is a jsonb aggregate \
              the statement builds"
)]

use serde_json::Value;
use sqlx::Row;
use sqlx::postgres::PgRow;
use uuid::Uuid;

use crate::ids::EhrId;
use crate::storage::error::StorageError;
use crate::storage::version_repo::content::ServedContent;

/// What a set of served versions carried, for the access record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ServedFacts {
    /// The distinct origins, sorted and capped at the record cap.
    pub(crate) origins: Vec<String>,
    /// The true number of distinct origins behind [`Self::origins`].
    pub(crate) origin_count: u64,
    /// The distinct `(EHR, kind, template id, root archetype id)` tuples of
    /// the served versions, sorted.
    pub(crate) content: Vec<ServedContent>,
}

/// The `(ehr_id, kind, template_id, root archetype)` tuple the served-content
/// aggregate decodes into.
type ContentTuple = (Option<Uuid>, String, Option<String>, Option<String>);

/// The column holding the true distinct origin count.
pub(crate) const SERVED_TOTAL_COL: &str = "served_total";
/// The column holding the capped, sorted origin set.
pub(crate) const SERVED_ORIGINS_COL: &str = "served_origins";
/// The column holding the sorted content tuples.
pub(crate) const SERVED_CONTENT_COL: &str = "served_content";

/// The facts the first served row of a statement that selects them carries.
///
/// # Errors
/// [`StorageError::Database`] when a facts column cannot be read;
/// [`StorageError::InvalidRows`] when the row carries no facts, when the
/// aggregated content does not decode, or when the distinct count is
/// negative.
pub(crate) fn facts_of(row: &PgRow) -> Result<ServedFacts, StorageError> {
    let total: Option<i64> = row.try_get(SERVED_TOTAL_COL)?;
    let Some(total) = total else {
        return Err(StorageError::InvalidRows(
            "the first served row carries no served facts".to_owned(),
        ));
    };
    let set: Value = row.try_get(SERVED_ORIGINS_COL)?;
    let origins = set
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let content: Vec<ContentTuple> = serde_json::from_value(row.try_get(SERVED_CONTENT_COL)?)
        .map_err(|e| {
            StorageError::InvalidRows(format!("the served-content aggregate did not decode: {e}"))
        })?;
    Ok(ServedFacts {
        origins,
        origin_count: u64::try_from(total).map_err(|e| {
            StorageError::InvalidRows(format!(
                "the served-origin count {total} is not a count: {e}"
            ))
        })?,
        content: content
            .into_iter()
            .map(
                |(ehr_id, kind, template_id, root_archetype)| ServedContent {
                    ehr_id: ehr_id.map(EhrId),
                    kind,
                    template_id,
                    root_archetype,
                },
            )
            .collect(),
    })
}
