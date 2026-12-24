// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statements of the gate read of a write of an existing party.
//!
//! A logical party delete's finds in the same statement the standalone
//! relationships the delete retires with it (#7251), so a party with none
//! sends what a delete sent before. No openEHR spec governs the read: our own
//! design.

use std::sync::LazyLock;

use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::{PartyGate, SqlText, TIP_COLUMNS, Tip, one_target, party_of, tip_join};
use crate::ids::VoId;
use crate::storage::error::StorageError;

/// The statement of [`super::party`] for an existing target `$1`.
pub(super) static PARTY: LazyLock<String> = LazyLock::new(|| statement("", ""));

/// [`PARTY`] reading the policy and definition revisions through the
/// clinical door (#6252).
pub(super) static PARTY_DOOR: LazyLock<String> =
    LazyLock::new(|| statement(policy_revisions!(), ""));

/// The statement of [`super::party`] for an existing target `$1`, selecting `door`
/// and `extra` first.
fn statement(door: &'static str, extra: &'static str) -> String {
    let mut sql = SqlText::new();
    sql.push("SELECT ")
        .push(door)
        .push(extra)
        .push("now() AS ts, ")
        .push(TIP_COLUMNS)
        .push(concat!(
            ", (SELECT n.body IS NOT NULL FROM version n WHERE n.vo_id = t.vo_id ",
            " ORDER BY n.sys_version DESC LIMIT 1) AS newest_held, ",
            "(SELECT h.lifecycle_state FROM vo_head h WHERE h.vo_id = t.vo_id) AS head_lifecycle, ",
            "COALESCE((SELECT h.policy_party_at IS NOT NULL FROM vo_head h ",
            "          WHERE h.vo_id = t.vo_id), false) AS policy_marked, ",
            "lb.sys_version AS last_body_version, lb.lifecycle_state AS last_body_lifecycle, ",
            "lb.body AS last_body ",
            "FROM (VALUES (1)) AS one (x) "
        ));
    tip_join(&mut sql, &one_target(1), Tip::Head);
    sql.push(concat!(
        " LEFT JOIN LATERAL ( ",
        "    SELECT b.sys_version, b.lifecycle_state, b.body FROM version b ",
        "    WHERE b.vo_id = t.vo_id AND b.body IS NOT NULL ",
        "    ORDER BY b.sys_version DESC LIMIT 1 ",
        ") lb ON true"
    ));
    sql.finish()
}

/// The containers of the live standalone relationships whose source is `$1`,
/// each by its head, found by its source as `idx_version_hot_ehr` keys it; a
/// head under restriction of processing is left out, as every read path
/// leaves it out.
const SOURCED: &str = concat!(
    "ARRAY(SELECT h.vo_id FROM (SELECT DISTINCT c.vo_id FROM version c \
           WHERE c.ehr_id IS NULL AND c.kind = 'PARTY_RELATIONSHIP' AND ",
    crate::storage::party_source::source_key!("c"),
    " = $1::uuid) r \
     JOIN vo_head h ON h.vo_id = r.vo_id AND h.restricted_at IS NULL \
                   AND h.lifecycle_state <> '523' \
     JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                   AND v.sys_version = h.trunk_head_sys_version \
     WHERE v.body IS NOT NULL AND ",
    crate::storage::party_source::source_key!("v"),
    " = $1::uuid ORDER BY h.vo_id) AS sourced, "
);

/// The gate statement of a party delete.
static PARTY_RETIRING: LazyLock<String> = LazyLock::new(|| statement("", SOURCED));

/// [`PARTY_RETIRING`] reading the policy and definition revisions through the
/// clinical door (#6252).
static PARTY_RETIRING_DOOR: LazyLock<String> =
    LazyLock::new(|| statement(policy_revisions!(), SOURCED));

/// The gate of the logical delete of the party `vo_id`, as
/// [`super::party`] reads it, with the live standalone relationships whose
/// source it is.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn party_retiring(
    conn: &mut PgConnection,
    vo_id: VoId,
) -> Result<(PartyGate, Vec<VoId>), StorageError> {
    let door = crate::policy_register::observed::reads_clinical_door();
    let statement = if door {
        &PARTY_RETIRING_DOOR
    } else {
        &PARTY_RETIRING
    };
    let row = sqlx::query(sqlx::AssertSqlSafe(statement.as_str()))
        .bind(vo_id)
        .fetch_one(&mut *conn)
        .await?;
    let sourced: Vec<Uuid> = row.try_get("sourced")?;
    let gate = party_of(conn, &row, door).await?;
    Ok((gate, sourced.into_iter().map(VoId).collect()))
}

/// The statement of [`prior`]: what [`PARTY`] reads of the versions before a
/// write of the party `$1`, without its placement.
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
/// the versions before it, in one statement on `conn`.
///
/// A change of a CONTRIBUTION runs no gate read of its own, so it reads this
/// before it writes, when every version it sees is older (#7253).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn prior(conn: &mut PgConnection, vo_id: VoId) -> Result<super::Prior, StorageError> {
    let row = sqlx::query(PRIOR).bind(vo_id).fetch_one(&mut *conn).await?;
    Ok(super::Prior {
        previous_held: row
            .try_get::<Option<bool>, _>("newest_held")?
            .unwrap_or(false),
        marked: row.try_get("policy_marked")?,
        last_body: last_body(&row)?,
    })
}

/// The newest body the object `vo_id` held before its version `sys_version`,
/// off `prior` when the commit carries what its gate read found, else read.
///
/// A `prior` without a body is an answer: its statement saw every version
/// older than the commit, so a second read finds none either.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn body_before(
    conn: &mut PgConnection,
    (vo_id, sys_version): (VoId, i32),
    prior: Option<&super::Prior>,
) -> Result<Option<String>, StorageError> {
    if let Some(prior) = prior {
        return Ok(prior.last_body.as_ref().map(|(_, _, body)| body.clone()));
    }
    Ok(sqlx::query_scalar(
        "SELECT v.body FROM version v WHERE v.vo_id = $1 AND v.sys_version < $2 \
         AND v.body IS NOT NULL ORDER BY v.sys_version DESC LIMIT 1",
    )
    .bind(vo_id)
    .bind(sys_version)
    .fetch_optional(&mut *conn)
    .await?)
}

/// The newest version holding a body a [`PARTY`] or [`PRIOR`] row names:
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
