// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the store lost patient identifiers to a refill by a release candidate up to
//! 6.0.0-rc22 (#8881). No openEHR spec governs the rows: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use super::{DELETED, PAGE, stored_heads};
use crate::party_binding::BindingMapping;
use crate::storage::error::StorageError;
use crate::versioning::Kind;

/// Whether a `PERSON` carries a patient identifier at the path of `mapping` and has no
/// row, read on `conn` up to the first one.
///
/// # Errors
/// [`StorageError`] when the store does not answer or a body does not read.
pub(crate) async fn any(
    conn: &mut PgConnection,
    mapping: &BindingMapping,
) -> Result<bool, StorageError> {
    let Some((template, _)) = mapping.patient_identifier_path() else {
        return Ok(false);
    };
    let mut after = Uuid::nil();
    loop {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT h.vo_id FROM vo_head h \
             WHERE h.kind = 'PERSON' AND h.lifecycle_state <> $1 AND h.vo_id > $2 \
               AND (h.template_id IS NULL OR lower(btrim(h.template_id)) = $3) \
               AND NOT EXISTS (SELECT 1 FROM binding_patient_identifier b \
                                WHERE b.holder_id = h.vo_id) \
             ORDER BY h.vo_id LIMIT $4",
        )
        .bind(DELETED)
        .bind(after)
        .bind(template)
        .bind(PAGE)
        .fetch_all(&mut *conn)
        .await?;
        let Some(&last) = ids.last() else {
            return Ok(false);
        };
        let heads = stored_heads(conn, mapping, Kind::Person, Some(&ids), None).await?;
        let missed = heads.iter().any(|head| {
            head.grant_head()
                .live()
                .is_some_and(|facts| !facts.patient_identifiers.is_empty())
        });
        if missed {
            return Ok(true);
        }
        after = last;
    }
}
