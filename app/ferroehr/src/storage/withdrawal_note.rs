// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The note a party's version leaves for the journal of withdrawals, written by
//! the statement that writes the version. No openEHR spec governs a restore:
//! our own design (#8361).

use sqlx::PgConnection;
use uuid::Uuid;

use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::storage::sql_text::{SqlText, Token};

/// Whether a version may end an access: a later version of a `ROLE`, a `GROUP`
/// or a `PARTY_RELATIONSHIP`, and one that deletes a party or sets it inactive
/// (RM common master06 §Version Lifecycle). A first version withdraws nothing.
pub(crate) fn withdraws(
    ehr_id: Option<EhrId>,
    kind: &str,
    sys_version: i32,
    lifecycle_state: &str,
) -> bool {
    ehr_id.is_none()
        && sys_version > 1
        && (matches!(kind, "ROLE" | "GROUP" | "PARTY_RELATIONSHIP")
            || matches!(lifecycle_state, "523" | "800" | "801"))
}

/// Writes to `sql` the CTE that notes the version of `object` in
/// `lifecycle_state`, once the CTE `v` wrote it.
pub(in crate::storage) fn cte(sql: &mut SqlText, object: Token, lifecycle_state: Token) {
    sql.push(", wn AS ( INSERT INTO withdrawal_note (object_id, lifecycle_state) SELECT ")
        .token(object)
        .push(", ")
        .token(lifecycle_state)
        .push(" FROM v )");
}

/// Notes those of `versions` that may end an access, in one statement: for an
/// import, which writes its versions on its own. Each is an object, its EHR and
/// its kind, and the ordinal and the lifecycle state of the version.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(in crate::storage) async fn note(
    tx: &mut PgConnection,
    versions: impl Iterator<Item = (VoId, Option<EhrId>, &str, i32, &str)>,
) -> Result<(), StorageError> {
    let (objects, states): (Vec<Uuid>, Vec<&str>) = versions
        .filter(|(_, ehr_id, kind, sys_version, state)| {
            withdraws(*ehr_id, kind, *sys_version, state)
        })
        .map(|(object, .., state)| (object.0, state))
        .unzip();
    if objects.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO withdrawal_note (object_id, lifecycle_state) \
         SELECT * FROM unnest($1::uuid[], $2::text[])",
    )
    .bind(objects)
    .bind(states)
    .execute(tx)
    .await?;
    Ok(())
}
