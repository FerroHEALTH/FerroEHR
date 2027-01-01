// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refill of the grant rows: every row goes, and those of each party head come
//! back. No openEHR spec governs the rows: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::party_binding::grants::store::{GrantHead, revise, steps};
use crate::party_binding::step::{Tag, batch, differ};
use crate::storage::error::StorageError;
use crate::versioning::Kind;

/// Deletes every grant row, on `tx`, before a refill.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn clear(tx: &mut PgConnection) -> Result<(), StorageError> {
    for statement in [
        "DELETE FROM binding_client",
        "DELETE FROM binding_capability",
        "DELETE FROM binding_provider",
        "DELETE FROM binding_caller_fact",
        "DELETE FROM binding_record_subject",
        "DELETE FROM binding_patient_identifier",
    ] {
        sqlx::query(statement).execute(&mut *tx).await?;
    }
    Ok(())
}

/// Writes the grant rows of `heads`, parties of `kind`, on the refill's `tx` after
/// [`clear`]: one statement for each party, since there is nothing to delete, and one for
/// the stamps of them all.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn fill(
    tx: &mut PgConnection,
    kind: Kind,
    heads: impl Iterator<Item = GrantHead<'_>>,
) -> Result<(), StorageError> {
    let mut stamped = Vec::new();
    let mut revised = Vec::new();
    for head in heads {
        let (_, came) = steps(kind, head);
        let written = batch(tx, came).await?;
        stamped.extend(super::caller::store::changed(&written));
        if differ(&written, Tag::SubjectsGone, Tag::SubjectsCame) {
            stamped.push(head.vo_id);
        }
        if written.iter().any(|row| row.tag == Tag::Grants) {
            revised.push(head.vo_id);
        }
    }
    super::caller::store::finish(tx, stamped).await?;
    if !revised.is_empty() {
        revise(tx, &revised).await?;
        super::live::note_change();
    }
    Ok(())
}

/// Stamps every party after a refill, on `tx`, as the nil UUID, so every
/// replica reads the rebuilt rows.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn refilled(tx: &mut PgConnection) -> Result<(), StorageError> {
    revise(tx, &[Uuid::nil()]).await?;
    super::live::note_change();
    Ok(())
}
