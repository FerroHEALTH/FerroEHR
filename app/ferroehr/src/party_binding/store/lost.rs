// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the store misses patient identifier rows, and whether it lost them (#8881).
//!
//! A refill by a release candidate up to 6.0.0-rc22 emptied the table. A changed patient
//! mapping leaves a `PERSON` without a row as well, and nothing is lost then. The mapping
//! that every row was last there for is recorded (`binding_patient_mapping`), which tells the
//! two apart. One that finds no number in any `PERSON` proves nothing and is not recorded.
//! No openEHR spec governs the rows: our own design.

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
/// and has no row, up to the first one. When none does, the store is recorded as whole
/// ([`record`]).
///
/// # Errors
/// [`StorageError`] when the store does not answer or a body does not read.
pub(crate) async fn look(
    conn: &mut PgConnection,
    mapping: &BindingMapping,
) -> Result<Option<MissingNumbers>, StorageError> {
    if any(conn, mapping, Rows::Missing).await? {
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

/// Records that the store has every row for `mapping`, when it finds a number in a `PERSON`
/// or there is no `PERSON` that could have lost one.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn record(
    conn: &mut PgConnection,
    mapping: &BindingMapping,
) -> Result<(), StorageError> {
    if mapping.patient_identifier_path().is_none() {
        return Ok(());
    }
    let known: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM binding_patient_mapping WHERE digest = $1)")
            .bind(mapping.patient_digest())
            .fetch_one(&mut *conn)
            .await?;
    if known {
        return Ok(());
    }
    let nobody: bool =
        sqlx::query_scalar("SELECT NOT EXISTS (SELECT FROM vo_head WHERE kind = 'PERSON')")
            .fetch_one(&mut *conn)
            .await?;
    if !nobody && !any(conn, mapping, Rows::Written).await? {
        return Ok(());
    }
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

/// Which `PERSON`s [`any`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rows {
    /// Those without a patient identifier row.
    Missing,
    /// Those with one that is no sign-in's.
    Written,
}

/// Whether one of the `PERSON`s of `rows` carries a patient identifier at the path of
/// `mapping`, and for [`Rows::Written`] one that is no sign-in's, read on `conn` up to the
/// first one.
///
/// # Errors
/// [`StorageError`] when the store does not answer or a body does not read.
async fn any(
    conn: &mut PgConnection,
    mapping: &BindingMapping,
    rows: Rows,
) -> Result<bool, StorageError> {
    if mapping.patient_identifier_path().is_none() {
        return Ok(false);
    }
    let page = match rows {
        Rows::Missing => {
            "SELECT h.vo_id FROM vo_head h \
             WHERE h.kind = 'PERSON' AND h.lifecycle_state <> $1 AND h.vo_id > $2 \
               AND NOT EXISTS (SELECT FROM binding_patient_identifier b \
                                WHERE b.holder_id = h.vo_id) \
             ORDER BY h.vo_id LIMIT $3"
        }
        Rows::Written => {
            "SELECT h.vo_id FROM vo_head h \
             WHERE h.kind = 'PERSON' AND h.lifecycle_state <> $1 AND h.vo_id > $2 \
               AND EXISTS (SELECT FROM binding_patient_identifier b \
                            WHERE b.holder_id = h.vo_id AND b.sign_in IS NOT TRUE) \
             ORDER BY h.vo_id LIMIT $3"
        }
    };
    let mut after = Uuid::nil();
    loop {
        let ids: Vec<Uuid> = sqlx::query_scalar(page)
            .bind(DELETED)
            .bind(after)
            .bind(PAGE)
            .fetch_all(&mut *conn)
            .await?;
        let Some(&last) = ids.last() else {
            return Ok(false);
        };
        let heads = stored_heads(conn, mapping, Kind::Person, Some(&ids), None).await?;
        let found = heads.iter().any(|head| {
            head.grant_head().live().is_some_and(|facts| {
                facts.patient_identifiers.iter().any(|number| {
                    rows == Rows::Missing || !facts.sign_in_types.contains(&number.id_type)
                })
            })
        });
        if found {
            return Ok(true);
        }
        after = last;
    }
}
