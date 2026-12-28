// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The compositions whose rows name no template although their content states
//! one, and the statements that fill them from the root nodes. No openEHR spec
//! governs these columns: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use super::import::lock_containers;
use crate::ids::VoId;
use crate::storage::error::StorageError;
use crate::storage::template_repo::{MAX_STATED_BYTES, name_stated_templates};

/// At most `limit` of the objects listed with a version that has content and
/// names no template (`version_without_template`), in id order.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub(crate) async fn without_template(
    conn: &mut PgConnection,
    limit: i64,
) -> Result<Vec<VoId>, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT vo_id FROM version_without_template ORDER BY vo_id LIMIT $1")
            .bind(limit)
            .fetch_all(&mut *conn)
            .await?,
    )
}

/// What one batch of [`fill_template`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Filled {
    /// The versions that name their template now.
    pub(crate) versions: u64,
    /// The versions whose content states a name longer than the store keeps.
    pub(crate) too_long: u64,
}

/// Writes to each version of `objects` that names no template the one its root
/// node states, and to each head row that names none the last one stated up to the
/// version it names, and takes the objects off the list.
///
/// The objects are locked as a commit locks them ([`lock_containers`]).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub(crate) async fn fill_template(
    tx: &mut PgConnection,
    objects: &[VoId],
) -> Result<Filled, StorageError> {
    lock_containers(&mut *tx, objects.iter().copied()).await?;
    let ids: Vec<Uuid> = objects.iter().map(|object| object.0).collect();
    let stated: Vec<(Uuid, i32, String)> = sqlx::query_as(
        "SELECT s.vo_id, s.sys_version, s.stated FROM ( \
             SELECT v.vo_id, v.sys_version, \
                    n.data #>> '{archetype_details,template_id,value}' AS stated \
             FROM version v JOIN node n ON n.tier = v.tier AND n.vo_id = v.vo_id \
              AND n.sys_version = v.content_key AND n.num = 0 \
             WHERE v.vo_id = ANY($1) AND v.kind = 'COMPOSITION' \
               AND v.template_id IS NULL AND v.body IS NOT NULL) s \
         WHERE s.stated IS NOT NULL",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    let mut too_long = 0;
    let (mut vo_ids, mut ordinals, mut names) = (Vec::new(), Vec::new(), Vec::new());
    for (vo_id, ordinal, name) in stated {
        if name.len() > MAX_STATED_BYTES {
            too_long += 1;
            continue;
        }
        vo_ids.push(vo_id);
        ordinals.push(ordinal);
        names.push(name);
    }
    name_stated_templates(&mut *tx, &names.iter().map(String::as_str).collect()).await?;
    let versions = sqlx::query(
        "UPDATE version v SET template_id = s.stated \
         FROM unnest($1::uuid[], $2::int[], $3::text[]) AS s(vo_id, sys_version, stated) \
         WHERE v.vo_id = s.vo_id AND v.sys_version = s.sys_version AND v.template_id IS NULL",
    )
    .bind(vo_ids)
    .bind(ordinals)
    .bind(names)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query(
        "UPDATE vo_head h SET template_id = s.template_id \
         FROM (SELECT DISTINCT ON (v.vo_id) v.vo_id, v.template_id \
               FROM version v JOIN vo_head k ON k.vo_id = v.vo_id AND k.tier = v.tier \
               WHERE v.vo_id = ANY($1) AND v.template_id IS NOT NULL \
                 AND v.sys_version <= k.trunk_head_sys_version \
               ORDER BY v.vo_id, v.sys_version DESC) s \
         WHERE h.vo_id = s.vo_id AND h.template_id IS NULL AND h.kind = 'COMPOSITION' \
           AND h.lifecycle_state <> '523'",
    )
    .bind(&ids)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM version_without_template WHERE vo_id = ANY($1)")
        .bind(ids)
        .execute(&mut *tx)
        .await?;
    Ok(Filled { versions, too_long })
}
