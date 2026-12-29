// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The note a party's version leaves for the journal of withdrawals, written by
//! the statement that writes the version. No openEHR spec governs a restore:
//! our own design (#8361).

use sqlx::PgConnection;
use uuid::Uuid;

use crate::ids::{EhrId, VoId};
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::Facts;
use crate::party_binding::store::parsed;
use crate::storage::error::StorageError;
use crate::storage::sql_text::{SqlText, Token};
use crate::storage::version_repo::gate::Prior;
use crate::versioning::Kind;

/// Whether a version may end an access: every later version of a party or a
/// relationship, unless its writer showed that it `keeps_access`
/// ([`keeps_access`]). A first version withdraws nothing.
pub(crate) const fn withdraws(ehr_id: Option<EhrId>, sys_version: i32, keeps_access: bool) -> bool {
    ehr_id.is_none() && sys_version > 1 && !keeps_access
}

/// Whether a new version of `kind` in `lifecycle_state`, whose body holds `facts`,
/// leaves who may do what as the versions before it, `prior`, left it.
///
/// [`Facts`] is all of a party a binding or a grant is derived from, so two equal
/// ones say the same of every login, client, provider and role, whatever kind of
/// access is added to it later. A `ROLE`, a `GROUP` and a `PARTY_RELATIONSHIP` are
/// access as a whole and are not compared.
pub(crate) fn keeps_access(
    mapping: &BindingMapping,
    (kind, lifecycle_state): (Kind, &str),
    facts: Option<&Facts>,
    prior: &Prior,
) -> bool {
    if !matches!(kind, Kind::Person | Kind::Agent | Kind::Organisation) || !prior.previous_held {
        return false;
    }
    let (Some(facts), Some((_, before, body))) = (facts, &prior.last_body) else {
        return false;
    };
    // NOTE: our own design, a body that does not read shows nothing, so its version is noted.
    before == lifecycle_state && parsed(kind, body, mapping).is_ok_and(|held| held == *facts)
}

/// Writes to `sql` the CTE that notes the party `object`, once the CTE `v` wrote its
/// version, where a journal is kept.
pub(in crate::storage) fn cte(sql: &mut SqlText, object: Token) {
    sql.push(", wn AS ( INSERT INTO withdrawal_note (object_id) SELECT ")
        .token(object)
        .push(" FROM v WHERE (SELECT h.kept FROM withdrawal_head h) )");
}

/// Notes those of `versions` that may end an access, in one statement: for an
/// import, which writes its versions on its own and compares none of them. Each is
/// an object, its EHR, and the ordinal of the version.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(in crate::storage) async fn note(
    tx: &mut PgConnection,
    versions: impl Iterator<Item = (VoId, Option<EhrId>, i32)>,
) -> Result<(), StorageError> {
    let objects: Vec<Uuid> = versions
        .filter(|(_, ehr_id, sys_version)| withdraws(*ehr_id, *sys_version, false))
        .map(|(object, ..)| object.0)
        .collect();
    if objects.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO withdrawal_note (object_id) SELECT n.id FROM unnest($1::uuid[]) AS n (id) \
          WHERE (SELECT h.kept FROM withdrawal_head h)",
    )
    .bind(objects)
    .execute(tx)
    .await?;
    Ok(())
}
