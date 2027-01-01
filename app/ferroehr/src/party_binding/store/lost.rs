// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the store misses patient identifier rows, and whether it lost them (#8881).
//!
//! A refill by a release candidate up to 6.0.0-rc22 emptied the table. A changed patient
//! mapping leaves a `PERSON` without a row as well, and nothing is lost then. The mapping
//! that every row was last there for is recorded (`binding_patient_mapping`), which tells the
//! two apart. No openEHR spec governs the rows: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use super::{DELETED, PAGE, stored_heads};
use crate::party_binding::BindingMapping;
use crate::storage::error::StorageError;
use crate::versioning::Kind;

/// Why a `PERSON` with a patient identifier has no row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingNumbers {
    /// The store lost it, or nothing says that it ever had them all.
    Lost,
    /// The patient mapping is another one than the store had every row for.
    MappingChanged,
}

/// Looks on `conn` whether a `PERSON` carries a patient identifier at the path of `mapping`
/// and has no row, up to the first one. When none does, the store has every row for
/// `mapping`, which is recorded.
///
/// # Errors
/// [`StorageError`] when the store does not answer or a body does not read.
pub(crate) async fn look(
    conn: &mut PgConnection,
    mapping: &BindingMapping,
) -> Result<Option<MissingNumbers>, StorageError> {
    if any(conn, mapping).await? {
        return Ok(Some(if changed(conn, mapping).await? {
            MissingNumbers::MappingChanged
        } else {
            MissingNumbers::Lost
        }));
    }
    record(conn, mapping).await?;
    Ok(None)
}

/// Whether the store had every row for another patient mapping than `mapping`. A store that
/// says nothing of it had none that is known.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn changed(
    conn: &mut PgConnection,
    mapping: &BindingMapping,
) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM binding_patient_mapping WHERE digest <> $1)",
        )
        .bind(mapping.patient_digest())
        .fetch_one(&mut *conn)
        .await?,
    )
}

/// Records that the store has every row for `mapping`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn record(
    conn: &mut PgConnection,
    mapping: &BindingMapping,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO binding_patient_mapping AS m (digest) VALUES ($1) \
         ON CONFLICT (singleton) DO UPDATE SET digest = EXCLUDED.digest, whole_at = now() \
          WHERE m.digest <> EXCLUDED.digest",
    )
    .bind(mapping.patient_digest())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Whether a `PERSON` carries a patient identifier at the path of `mapping` and has no
/// row, read on `conn` up to the first one.
///
/// # Errors
/// [`StorageError`] when the store does not answer or a body does not read.
async fn any(conn: &mut PgConnection, mapping: &BindingMapping) -> Result<bool, StorageError> {
    if mapping.patient_identifier_path().is_none() {
        return Ok(false);
    }
    let mut after = Uuid::nil();
    loop {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT h.vo_id FROM vo_head h \
             WHERE h.kind = 'PERSON' AND h.lifecycle_state <> $1 AND h.vo_id > $2 \
               AND NOT EXISTS (SELECT 1 FROM binding_patient_identifier b \
                                WHERE b.holder_id = h.vo_id) \
             ORDER BY h.vo_id LIMIT $3",
        )
        .bind(DELETED)
        .bind(after)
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
