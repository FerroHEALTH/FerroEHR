// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient identifiers a refill by a release candidate up to 6.0.0-rc22 lost,
//! derived again from the stored `PERSON`s (#8881). No openEHR spec governs the
//! rows: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use super::{DELETED, stored_heads};
use crate::ids::VoId;
use crate::party_binding::BindingMapping;
use crate::party_binding::grants::caller::patient;
use crate::storage::error::StorageError;
use crate::storage::version_repo::import::lock_containers;
use crate::versioning::Kind;

/// The step's row in `party_pending_step`.
const STEP: &str = "patient_identifiers";

/// The `PERSON`s one read looks at.
const PAGE: i64 = 200;

/// One page of the `PERSON`s that hold no patient identifier row.
pub(crate) struct Page {
    /// The last container looked at, where the next page begins.
    pub(crate) last: Uuid,
    /// Those whose stored body carries a patient identifier.
    pub(crate) lost: Vec<VoId>,
}

/// Whether the store still has the step to run.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn open(conn: &mut PgConnection) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM party_pending_step WHERE step = $1)")
            .bind(STEP)
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// Records that the step is done.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn close(conn: &mut PgConnection) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM party_pending_step WHERE step = $1")
        .bind(STEP)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The next page after `after`, in container order; `None` past the last one.
///
/// # Errors
/// [`StorageError`] when the store does not answer or a body does not read.
pub(crate) async fn page(
    conn: &mut PgConnection,
    mapping: &BindingMapping,
    after: Uuid,
) -> Result<Option<Page>, StorageError> {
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
        return Ok(None);
    };
    let heads = stored_heads(conn, mapping, Kind::Person, Some(&ids), None).await?;
    let lost = heads
        .iter()
        .filter(|head| {
            head.grant_head()
                .live()
                .is_some_and(|facts| !facts.patient_identifiers.is_empty())
        })
        .map(|head| VoId(head.vo_id))
        .collect();
    Ok(Some(Page { last, lost }))
}

/// Writes the patient identifier rows of the `PERSON` `person` from its stored
/// head, on `tx`.
///
/// The container is locked as a commit locks it and the head is read after, so
/// the rows are those of the last commit.
///
/// # Errors
/// [`StorageError`] when the store does not answer or the body does not read.
pub(crate) async fn restore(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    person: VoId,
) -> Result<(), StorageError> {
    lock_containers(&mut *tx, [person]).await?;
    for head in stored_heads(tx, mapping, Kind::Person, Some(&[person.0]), None).await? {
        patient::replace(tx, head.grant_head()).await?;
    }
    Ok(())
}
