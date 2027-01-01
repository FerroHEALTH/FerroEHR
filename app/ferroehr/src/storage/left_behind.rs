// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What stays with a document when a person moves it to another record (#8847).
//!
//! A copy is a new `VERSIONED_COMPOSITION`, so what names the old one, or was added to one
//! `VERSION` of it, does not come along: an `ATTESTATION` and a signature are of the version
//! they were made for (RM Common IM, Attestation and Digital Signature). No openEHR spec
//! governs a move between two records of one system: our own design.

use std::collections::BTreeMap;

use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::versioning::Kind;

/// What a move of one document leaves with the deleted one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct LeftBehind {
    /// How many attestations its latest version has.
    pub attestations: i64,
    /// Whether the client that wrote its latest version signed it.
    pub signed: bool,
    /// How many tags name it or one of its versions.
    pub tags: i64,
    /// How many other documents and folders of the record name it, in a link or as an item.
    pub named_by: i64,
    /// How many versions it has before the latest one.
    pub earlier_versions: i64,
}

impl LeftBehind {
    /// Whether somebody signed or attested what would be copied.
    #[must_use]
    pub const fn vouched_for(&self) -> bool {
        self.signed || self.attestations > 0
    }
}

/// What a move would leave behind of each document that stands in `ehr_id`.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn left_behind(
    pool: &PgPool,
    ehr_id: EhrId,
) -> Result<BTreeMap<VoId, LeftBehind>, StorageError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        vo_id: Uuid,
        #[sqlx(flatten)]
        left: LeftBehind,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "WITH named AS MATERIALIZED ( \
           SELECT lower(m.id[1]) AS id, count(DISTINCT n.vo_id) AS times \
             FROM vo_head h \
             JOIN node n ON n.tier = h.tier AND n.vo_id = h.vo_id \
                        AND n.sys_version = h.head_sys_version \
            CROSS JOIN LATERAL regexp_matches(concat(n.data::text, n.shared::text), \
              '([0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})', 'g') AS m (id) \
            WHERE h.ehr_id = $1 AND h.lifecycle_state <> '523' \
              AND lower(m.id[1]) <> h.vo_id::text \
            GROUP BY 1) \
         SELECT h.vo_id, v.signature_client_supplied AS signed, \
                (SELECT count(*) FROM vo_attestation t \
                  WHERE t.vo_id = h.vo_id AND t.sys_version = h.head_sys_version) \
                  + (a.attestation IS NOT NULL)::int AS attestations, \
                (SELECT count(*) FROM item_tag t WHERE t.target_vo_id = h.vo_id) AS tags, \
                COALESCE((SELECT n.times FROM named n WHERE n.id = h.vo_id::text), 0) AS named_by, \
                (SELECT count(*) FROM version o WHERE o.vo_id = h.vo_id) - 1 AS earlier_versions \
           FROM vo_head h \
           JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                         AND v.sys_version = h.head_sys_version \
           LEFT JOIN commit_audit a ON a.id = v.commit_audit_id \
          WHERE h.ehr_id = $1 AND h.kind = $2 AND h.lifecycle_state <> '523'",
    )
    .bind(ehr_id)
    .bind(Kind::Composition.as_str())
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (VoId(row.vo_id), row.left))
        .collect())
}

/// What a move may not leave with a document without a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct StaysBehind {
    /// Whether a restriction in force names the document itself.
    pub restricted: bool,
    /// Whether a professional holds it back from the patient (EHDS Art. 3(3)).
    pub held_back: bool,
    /// How many attestations its latest version has, as [`LeftBehind`] counts them.
    pub attestations: i64,
}

/// What a move of the document `vo_id` of `ehr_id` would leave, read on the transaction of the
/// move; nobody attests its latest version or holds it back beside from here on. `None` once it
/// is erased.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn stays_behind(
    tx: &mut PgConnection,
    (ehr_id, vo_id): (EhrId, VoId),
) -> Result<Option<StaysBehind>, StorageError> {
    // NOTE: PostgreSQL 19, Explicit Locking: an ATTESTATION takes FOR KEY SHARE on the version it
    // names, which FOR UPDATE waits for, as it does for a hold, which writes the head.
    sqlx::query(
        "SELECT FROM version v JOIN vo_head h ON v.tier = h.tier AND v.vo_id = h.vo_id \
                AND v.sys_version = h.head_sys_version \
          WHERE h.vo_id = $1 FOR UPDATE OF v, h",
    )
    .bind(vo_id)
    .execute(&mut *tx)
    .await?;
    Ok(sqlx::query_as(
        "SELECT EXISTS (SELECT FROM restriction r WHERE r.ehr_id = $1 AND r.vo_id = h.vo_id \
                          AND r.lifted_at IS NULL) AS restricted, \
                EXISTS (SELECT FROM access_delay d WHERE d.ehr_id = $1 AND d.vo_id = h.vo_id \
                          AND d.basis = 'professional' AND d.released_at IS NULL \
                          AND d.withheld_until > now()) AS held_back, \
                (SELECT count(*) FROM vo_attestation t \
                  WHERE t.vo_id = h.vo_id AND t.sys_version = h.head_sys_version) \
                  + (a.attestation IS NOT NULL)::int AS attestations \
           FROM vo_head h \
           JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                         AND v.sys_version = h.head_sys_version \
           LEFT JOIN commit_audit a ON a.id = v.commit_audit_id \
          WHERE h.vo_id = $2",
    )
    .bind(ehr_id)
    .bind(vo_id)
    .fetch_optional(&mut *tx)
    .await?)
}
