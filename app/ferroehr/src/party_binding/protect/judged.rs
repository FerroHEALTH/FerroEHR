// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version of a party or a relationship the protection rules judge, whether
//! a commit wrote it or an import is about to.

use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::versioning::Kind;
use crate::versioning::change::Committed;

/// The version of a party or a relationship the rules judge: its object, its
/// kind and its commit ordinal.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Judged {
    /// The object's kind.
    pub(crate) kind: Kind,
    /// The object.
    pub(crate) vo_id: VoId,
    /// The version's commit ordinal in the object.
    pub(crate) sys_version: i32,
}

impl From<&Committed> for Judged {
    fn from(committed: &Committed) -> Self {
        Self {
            kind: committed.kind,
            vo_id: committed.vo_id,
            sys_version: committed.sys_version,
        }
    }
}

/// The stored body of the version `sys_version` of `vo_id`, `None` when it
/// holds none.
pub(crate) async fn body(
    tx: &mut PgConnection,
    vo_id: VoId,
    sys_version: i32,
) -> Result<Option<String>, ServiceError> {
    Ok(
        sqlx::query_scalar(
            "SELECT v.body FROM version v WHERE v.vo_id = $1 AND v.sys_version = $2",
        )
        .bind(vo_id)
        .bind(sys_version)
        .fetch_optional(&mut *tx)
        .await?
        .flatten(),
    )
}

/// Whether the `versions` of `vo_id` are in one lifecycle state.
pub(super) async fn one_state(
    tx: &mut PgConnection,
    vo_id: VoId,
    versions: [i32; 2],
) -> Result<bool, ServiceError> {
    let states: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT v.lifecycle_state) FROM version v \
         WHERE v.vo_id = $1 AND v.sys_version = ANY($2)",
    )
    .bind(vo_id)
    .bind(versions)
    .fetch_one(&mut *tx)
    .await?;
    Ok(states == 1)
}
