// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version of a party or a relationship the protection rules judge, whether
//! a commit wrote it or an import is about to.

use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::Facts;
use crate::party_binding::store::parsed;
use crate::storage::version_repo::gate::Prior;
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

/// What the version before the one `judged` names held, whose body holds `facts`: off
/// `prior`, what the commit's gate read found, when there is one. `None` after a delete and
/// for a first version.
///
/// # Errors
/// A storage error when the version cannot be read.
pub(crate) async fn held_before(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    judged: Judged,
    facts: &Facts,
    prior: Option<&Prior>,
) -> Result<Option<Facts>, ServiceError> {
    let (_, previous) = super::versions(tx, judged, Some(facts), prior).await?;
    let Some(previous) = previous else {
        return Ok(None);
    };
    let read;
    let held = match prior.and_then(|prior| prior.last_body.as_ref()) {
        Some((last, _, body)) if *last == previous => Some(body),
        _ => {
            read = body(tx, judged.vo_id, previous).await?;
            read.as_ref()
        }
    };
    Ok(held
        .map(|body| parsed(judged.kind, body, mapping))
        .transpose()?)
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
