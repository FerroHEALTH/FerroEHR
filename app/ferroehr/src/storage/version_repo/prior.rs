// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a party write's binding hooks read of the versions before it.
//!
//! A change of a CONTRIBUTION runs no gate read of its own, so it reads this
//! in one statement (#7253). No openEHR spec governs the statements of a
//! write: our own design.

use sqlx::{PgConnection, Row};

use crate::ids::VoId;
use crate::storage::error::StorageError;
use crate::storage::version_repo::gate::Prior;

/// The statement of [`prior`]: what the party gate read ([`super::gate::party`])
/// reads of the versions before a write of the party `$1`, without its
/// placement.
const PRIOR: &str = concat!(
    "SELECT (SELECT n.body IS NOT NULL FROM version n WHERE n.vo_id = $1 ",
    "        ORDER BY n.sys_version DESC LIMIT 1) AS newest_held, ",
    "COALESCE((SELECT h.policy_party_at IS NOT NULL FROM vo_head h WHERE h.vo_id = $1), ",
    "         false) AS policy_marked, ",
    "lb.sys_version AS last_body_version, lb.lifecycle_state AS last_body_lifecycle, ",
    "lb.body AS last_body ",
    "FROM (VALUES (1)) AS one (x) LEFT JOIN LATERAL ( ",
    "    SELECT b.sys_version, b.lifecycle_state, b.body FROM version b ",
    "    WHERE b.vo_id = $1 AND b.body IS NOT NULL ",
    "    ORDER BY b.sys_version DESC LIMIT 1 ",
    ") lb ON true"
);

/// What the binding hooks of a write of the existing party `vo_id` read of
/// the versions before it, in one statement on `conn`, for a change of a
/// CONTRIBUTION, which runs no gate read of its own (#7253).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn prior(conn: &mut PgConnection, vo_id: VoId) -> Result<Prior, StorageError> {
    let row = sqlx::query(PRIOR).bind(vo_id).fetch_one(&mut *conn).await?;
    Ok(Prior {
        previous_held: row
            .try_get::<Option<bool>, _>("newest_held")?
            .unwrap_or(false),
        marked: row.try_get("policy_marked")?,
        last_body: last_body(&row)?,
    })
}

/// The newest version holding a body a party gate read or [`PRIOR`] row names:
/// its ordinal, its lifecycle state and the stored body.
pub(super) fn last_body(
    row: &sqlx::postgres::PgRow,
) -> Result<Option<(i32, String, String)>, StorageError> {
    Ok(match row.try_get::<Option<i32>, _>("last_body_version")? {
        Some(version) => Some((
            version,
            row.try_get("last_body_lifecycle")?,
            row.try_get("last_body")?,
        )),
        None => None,
    })
}
