// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Row I/O for the `ehr` table and the `ehr_folder` membership index.
//!
//! Covers the per-EHR reads/writes the EHR service chapter needs that are not
//! part of the versioned-object spine ([`crate::storage::version_repo`]).
//!
//! No openEHR spec governs the `ehr` / `ehr_folder` schema — it is our own
//! PG19-native design. The EHR concepts these
//! rows realize are arch-overview `master06-design_of_the_ehr.adoc` §The EHR
//! (root, `system_id`, `time_created`) and RM ehr `master04-ehr_package.adoc`
//! §EHR Creation / §Folders / §EHR Status. All *semantics* (subject sync
//! policy, directory-slot resolution, the `is_modifiable` write guard) stay in
//! the service layer, which calls these functions with plain inputs.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): stored canonical fragments — a typed \
              round-trip drops forward-compatible keys (the openEHR release strategy: minors are compatible supersets)"
)]

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgConnection, PgExecutor, PgPool, Row};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::storage::access_facts::refused_versions;
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::storage::version_repo::meta::{CurrentMeta, current_meta_row};

/// The `SELECT` of `EHR_STATUS` root node fragments of the EHR `$1`, ended by
/// `$tail`.
macro_rules! status_roots {
    ($tail:literal) => {
        concat!(
            "SELECT ext.node_fragment(n.data, n.rm_type, n.archetype, n.name, n.name_code, \
             n.name_terminology, n.value_type, n.value_num, n.value_text, n.value_code, \
             n.value_terminology, n.rm_version, n.language, n.encoding, n.origin_compact, \
             n.time_compact, n.party_self, n.uid_derived, \
             ext.version_uid(v.vo_id, v.creating_system_id, v.trunk_version, v.branch_number, \
             v.branch_version), v.template_id) FROM version v \
             JOIN node n ON n.vo_id = v.vo_id AND n.sys_version = v.content_key AND n.num = 0 ",
            $tail
        )
    };
}

/// The current `EHR_STATUS` root node fragment of an EHR, or `None`, read on
/// the caller's connection so a transaction sees what it has just written.
///
/// The EHR Extract import and the admin archive load hand it to
/// `service::ehr::status::ehr_promoted_columns`, so every path promotes the
/// same columns (RM ehr master04 §EHR Status, §EHR Active Status). The
/// fragment holds `subject.external_ref` inline, since a party proxy gets no
/// `node` row of its own. The promoted columns are our own storage design.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn current_status_root(
    tx: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<Option<Value>, StorageError> {
    Ok(sqlx::query_scalar(status_roots!(
        "JOIN vo_head h ON h.vo_id = v.vo_id AND h.trunk_head_sys_version = v.sys_version \
         WHERE v.ehr_id = $1 AND v.kind = 'EHR_STATUS'"
    ))
    .bind(ehr_id)
    .fetch_optional(&mut *tx)
    .await?)
}

/// The `EHR_STATUS` root node fragments of an EHR, the version added last
/// first, on the caller's connection.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn status_roots(
    tx: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<Vec<Value>, StorageError> {
    Ok(sqlx::query_scalar(status_roots!(
        "WHERE v.ehr_id = $1 AND v.kind = 'EHR_STATUS' \
         ORDER BY v.committed_at DESC, v.sys_version DESC"
    ))
    .bind(ehr_id)
    .fetch_all(&mut *tx)
    .await?)
}

/// The predicate that no restriction of processing in force names the
/// `EHR_STATUS` of the EHR the SQL expression `$ehr` names (GDPR Art. 18(2),
/// `docs/law/eu/gdpr/text.html`), for a value of the status read from its copy
/// on the EHR row.
///
/// It reads the register by `idx_restriction_in_force`, which holds the
/// restrictions in force alone, so a store with none probes an empty index
/// and reads no head row. A restriction of the whole EHR is on the `ehr` row,
/// which every statement judges. No openEHR spec governs it: our own design.
macro_rules! unrestricted_status {
    ($ehr:literal) => {
        concat!(
            "NOT EXISTS (SELECT FROM restriction status_mark \
             JOIN vo_head status_head ON status_head.vo_id = status_mark.vo_id \
             WHERE status_mark.ehr_id = ",
            $ehr,
            " AND status_mark.lifted_at IS NULL AND status_head.kind = 'EHR_STATUS')"
        )
    };
}
pub(crate) use unrestricted_status;

/// The id of the EHR whose `EHR_STATUS` names `(subject_id, namespace)`, for
/// a lookup by subject.
///
/// `None` too for one whose status alone is under a restriction of
/// processing, since the subject is a value of it. The write paths hold one
/// EHR per subject by [`ehr_id_by_subject`], which sees both.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_id_shown_by_subject(
    pool: &PgPool,
    subject_id: &str,
    namespace: &str,
) -> Result<Option<EhrId>, StorageError> {
    const SQL: &str = concat!(
        "SELECT e.id FROM ehr e WHERE e.subject_id = $1 AND e.subject_namespace = $2 AND ",
        unrestricted_status!("e.id")
    );
    Ok(sqlx::query_scalar(SQL)
        .bind(subject_id)
        .bind(namespace)
        .fetch_optional(&mut *acquire(pool).await?)
        .await?)
}

/// The id of the EHR whose promoted subject columns match `(subject_id,
/// namespace)`, or `None`. Served from the unique `ehr.subject_*` columns (one
/// EHR per subject — RM ehr master04 §EHR Status).
///
/// Generic over the executor (the one such read in this module): the
/// import/archive-load conflict pre-check must run on the caller's
/// transaction connection rather than take a second pooled connection while a
/// write transaction is open. A lookup by a caller reads
/// [`ehr_id_shown_by_subject`].
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_id_by_subject<'e>(
    executor: impl PgExecutor<'e>,
    subject_id: &str,
    namespace: &str,
) -> Result<Option<EhrId>, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT id FROM ehr WHERE subject_id = $1 AND subject_namespace = $2")
            .bind(subject_id)
            .bind(namespace)
            .fetch_optional(executor)
            .await?,
    )
}

/// The `(subject_id, EHR)` pairs of the EHRs whose current `EHR_STATUS`
/// subject `external_ref` has an `id.value` in `subject_ids` and a `type` in
/// `types`, ordered by subject then EHR, in any namespace.
///
/// A restricted `EHR_STATUS` names none (GDPR Art. 18(2),
/// `docs/law/eu/gdpr/text.html`).
///
/// The id is matched on the promoted `ehr.subject_id` column and the type on
/// the current `EHR_STATUS` root fragment, where `subject.external_ref` stays
/// inline (see [`current_status_root`]). An empty `subject_ids` makes no round
/// trip. No openEHR spec governs this read: our own storage design.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehrs_by_subject_ids(
    pool: &PgPool,
    subject_ids: &[String],
    types: &[&str],
) -> Result<Vec<(String, EhrId)>, StorageError> {
    if subject_ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as::<_, (String, EhrId)>(
        "SELECT e.subject_id, e.id FROM ehr e \
         JOIN vo_head h ON h.ehr_id = e.id AND h.kind = 'EHR_STATUS' \
             AND h.restricted_at IS NULL \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
             AND v.sys_version = h.trunk_head_sys_version \
         JOIN node n ON n.tier = v.tier AND n.vo_id = v.vo_id \
             AND n.sys_version = v.content_key AND n.num = 0 \
         WHERE e.subject_id = ANY($1) \
           AND ext.node_fragment(n.data, n.rm_type, n.archetype, n.name, n.name_code, \
               n.name_terminology, n.value_type, n.value_num, n.value_text, n.value_code, \
               n.value_terminology, n.rm_version, n.language, n.encoding, n.origin_compact, \
               n.time_compact, n.party_self, n.uid_derived, \
               ext.version_uid(v.vo_id, v.creating_system_id, v.trunk_version, \
               v.branch_number, v.branch_version), v.template_id) \
               #>> '{subject,external_ref,type}' = ANY($2) \
         ORDER BY e.subject_id, e.id",
    )
    .bind(subject_ids)
    .bind(types)
    .fetch_all(&mut *acquire(pool).await?)
    .await?)
}

/// What the row of an EHR tells whoever opens the record of the whole of it.
///
/// It names nobody, and is the same for every reader but one admitted by a
/// justification, who is not told of a doubt. No openEHR spec governs any of it: our
/// own design.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecordNotices {
    /// Since when the EHR is archived, whole or in part.
    pub archived_at: Option<jiff::Timestamp>,
    /// Since when a merge of the record's subject with another person is undone
    /// while nobody has decided yet whose the documents written meanwhile are
    /// (#8332).
    pub undone_merge_since: Option<jiff::Timestamp>,
    /// Since when a record that can be the subject's is in doubt, or this one is
    /// (#8840).
    pub in_doubt_since: Option<jiff::Timestamp>,
}

/// The undone merges a record waits on, each with since when
/// (`ehr.undone_merges`).
pub type UndoneMerges = BTreeMap<Uuid, jiff::Timestamp>;

impl RecordNotices {
    /// The notices of `row`, which selects `record_notices!`.
    ///
    /// # Errors
    /// Returns [`StorageError::Database`] when a column does not decode.
    pub(in crate::storage) fn read(row: &PgRow) -> Result<Self, StorageError> {
        let undone: Option<Json<UndoneMerges>> = row.try_get("undone_merges")?;
        Ok(Self {
            archived_at: row
                .try_get::<Option<jiff_sqlx::Timestamp>, _>("archived_at")?
                .map(jiff_sqlx::Timestamp::to_jiff),
            undone_merge_since: undone.and_then(|Json(merges)| merges.into_values().min()),
            in_doubt_since: row
                .try_get::<Option<jiff_sqlx::Timestamp>, _>("in_doubt_since")?
                .map(jiff_sqlx::Timestamp::to_jiff),
        })
    }
}

/// The promoted subject `(subject_id, subject_namespace)` of an EHR.
///
/// The columns of its current `EHR_STATUS` (RM ehr master04 §EHR Status), or
/// `None` when the EHR does not exist; either column is `None` when the status
/// names no subject.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_subject_columns(
    pool: &PgPool,
    ehr_id: EhrId,
) -> Result<Option<(Option<String>, Option<String>)>, StorageError> {
    Ok(sqlx::query_as::<_, (Option<String>, Option<String>)>(
        "SELECT subject_id, subject_namespace FROM ehr WHERE id = $1",
    )
    .bind(ehr_id)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?)
}

/// The subject the current `EHR_STATUS` of `ehr_id` names, read on the caller's
/// transaction; `None` when it names none.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub(crate) async fn subject_in(
    tx: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<Option<EhrSubject>, StorageError> {
    let columns = sqlx::query_as::<_, (Option<String>, Option<String>)>(
        "SELECT subject_namespace, subject_id FROM ehr WHERE id = $1",
    )
    .bind(ehr_id)
    .fetch_optional(&mut *tx)
    .await?;
    Ok(columns.and_then(|(namespace, id)| EhrSubject::stored(namespace, id)))
}

/// The statement [`ehr_summary_read`] runs, `$head` leading its select list.
// NOTE: our own design (#7721), the `EHR_STATUS` and `EHR_ACCESS` ids come from their head rows,
// which every committed object has, with no read of their versions.
macro_rules! ehr_summary_select {
    ($head:expr) => {
        concat!(
        "SELECT ", $head, record_notices!(), "e.system_id, e.time_created, e.restricted_at IS NOT NULL AS restricted, ",
        access_revision!("e.id"),
        ", s.vo_id AS status_vo, s.restricted_at IS NOT NULL AS status_restricted, a.vo_id AS access_vo, \
                f.folders, f.folders_changed_at \
         FROM ehr e \
         LEFT JOIN vo_head s ON s.ehr_id = e.id AND s.kind = 'EHR_STATUS' \
                            AND s.trunk_head_sys_version IS NOT NULL \
         LEFT JOIN vo_head a ON a.ehr_id = e.id AND a.kind = 'EHR_ACCESS' \
                            AND a.trunk_head_sys_version IS NOT NULL \
         LEFT JOIN LATERAL ( \
             SELECT array_agg(f.vo_id ORDER BY f.rank) \
                        FILTER (WHERE v.lifecycle_state <> '523') AS folders, \
                    max(GREATEST( \
                        CASE WHEN v.lifecycle_state = '523' THEN v.committed_at END, \
                        fc.created_at \
                    )) AS folders_changed_at \
             FROM ehr_folder f \
             JOIN version v ON v.vo_id = f.vo_id \
             JOIN vo_head h ON h.vo_id = v.vo_id AND h.trunk_head_sys_version = v.sys_version \
             CROSS JOIN LATERAL ( \
                 SELECT min(c.committed_at) AS created_at FROM version c WHERE c.vo_id = f.vo_id \
             ) fc \
             WHERE f.ehr_id = e.id \
         ) f ON true \
         WHERE e.id = $1"
        )
    };
}

/// The statement [`ehr_summary_read`] runs.
const EHR_SUMMARY_SQL: &str = ehr_summary_select!("");

/// [`EHR_SUMMARY_SQL`] with the party store's revisions, for a ride (#6320).
const EHR_SUMMARY_RIDE_SQL: &str = ehr_summary_select!(party_revisions!("$2"));

/// Reads the whole `GET /ehr/{ehr_id}` representation in ONE statement.
///
/// Returns the EHR header, the `EHR_STATUS` and `EHR_ACCESS` versioned-object
/// ids, the LIVE folder-hierarchy ids in `rank` order and the latest commit
/// that changed them, in one round trip (no openEHR spec governs read
/// batching: our own design).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_summary_read(
    pool: &PgPool,
    ehr_id: EhrId,
) -> Result<Option<EhrSummaryRead>, StorageError> {
    let door = crate::party_binding::request::door();
    let query = if crate::party_binding::request::reads_door() {
        sqlx::query(EHR_SUMMARY_RIDE_SQL)
            .bind(ehr_id)
            .bind(door.as_deref())
    } else {
        sqlx::query(EHR_SUMMARY_SQL).bind(ehr_id)
    };
    let Some(row) = query.fetch_optional(&mut *acquire(pool).await?).await? else {
        return Ok(None);
    };
    Ok(Some(EhrSummaryRead {
        system_id: row.try_get("system_id")?,
        time_created: row
            .try_get::<jiff_sqlx::Timestamp, _>("time_created")?
            .to_jiff(),
        status_vo: row.try_get("status_vo")?,
        access_vo: row.try_get("access_vo")?,
        folders: row
            .try_get::<Option<Vec<Uuid>>, _>("folders")?
            .unwrap_or_default(),
        folders_changed_at: row
            .try_get::<Option<jiff_sqlx::Timestamp>, _>("folders_changed_at")?
            .map(jiff_sqlx::Timestamp::to_jiff),
        restricted: row.try_get("restricted")?,
        status_restricted: row.try_get("status_restricted")?,
        notices: RecordNotices::read(&row)?,
        access_revision: crate::storage::access_projection::Revision::read(&row)?,
    }))
}

/// The latest commit that changed the folder hierarchies of `ehr_id`, as
/// [`EhrSummaryRead::folders_changed_at`] has it, of the versions the running
/// request may read: a hierarchy begins with the first of them.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn readable_folders_changed_at(
    pool: &PgPool,
    ehr_id: EhrId,
) -> Result<Option<jiff::Timestamp>, StorageError> {
    let mut conn = acquire(pool).await?;
    let rows = sqlx::query(
        "SELECT v.vo_id, v.sys_version, v.committed_at, \
                v.lifecycle_state = '523' AND v.sys_version = h.trunk_head_sys_version AS deletes \
         FROM ehr_folder f \
         JOIN version v ON v.vo_id = f.vo_id \
         JOIN vo_head h ON h.vo_id = v.vo_id \
         WHERE f.ehr_id = $1",
    )
    .bind(ehr_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut versions = Vec::with_capacity(rows.len());
    for row in &rows {
        let vo_id: VoId = row.try_get("vo_id")?;
        let ordinal: i32 = row.try_get("sys_version")?;
        let committed: jiff_sqlx::Timestamp = row.try_get("committed_at")?;
        let deletes: bool = row.try_get("deletes")?;
        versions.push((vo_id, ordinal, committed.to_jiff(), deletes));
    }
    let hierarchies: BTreeSet<VoId> = versions.iter().map(|(vo_id, ..)| *vo_id).collect();
    let hierarchies: Vec<VoId> = hierarchies.into_iter().collect();
    let refused = refused_versions(&mut conn, &hierarchies).await?;
    versions.retain(|(vo_id, ordinal, ..)| !refused.at(*vo_id, *ordinal));
    let mut begins: BTreeMap<VoId, jiff::Timestamp> = BTreeMap::new();
    for (vo_id, _, committed, _) in &versions {
        let first = begins.entry(*vo_id).or_insert(*committed);
        *first = (*first).min(*committed);
    }
    let ends = versions
        .iter()
        .filter(|(.., deletes)| *deletes)
        .map(|(_, _, committed, _)| *committed);
    Ok(begins.into_values().chain(ends).max())
}

/// The merged `GET /ehr/{ehr_id}` read ([`ehr_summary_read`]).
#[derive(Debug)]
pub struct EhrSummaryRead {
    /// The stored, immutable `EHR.system_id`.
    pub system_id: String,
    /// `EHR.time_created`.
    pub time_created: jiff::Timestamp,
    /// The `EHR_STATUS` versioned-object id.
    pub status_vo: Option<Uuid>,
    /// The `EHR_ACCESS` versioned-object id.
    pub access_vo: Option<Uuid>,
    /// The LIVE folder-hierarchy ids in `rank` order — the members of
    /// `EHR.folders` (RM ehr, EHR class `Folders_valid`; RM ehr master04
    /// §Folders). "Live" = the latest version exists and is not
    /// logically deleted (lifecycle `523`). Empty when the EHR indexes no
    /// live hierarchy.
    pub folders: Vec<Uuid>,
    /// The latest commit instant that changed `folders`: a hierarchy's
    /// creating commit or its logical delete. `None` when the EHR indexes no
    /// hierarchy.
    pub folders_changed_at: Option<jiff::Timestamp>,
    /// Whether the whole EHR is under a restriction of processing.
    pub restricted: bool,
    /// Whether its `EHR_STATUS` is, alone or with the whole EHR.
    pub status_restricted: bool,
    /// What the row tells of the whole record.
    pub notices: RecordNotices,
    /// The revision of the EHR's access settings row.
    pub access_revision: crate::storage::access_projection::Revision,
}

/// What a query that names the EHR `ehr_id` reads of its row; `None` when it does not exist.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn named_ehr(pool: &PgPool, ehr_id: EhrId) -> Result<Option<NamedEhr>, StorageError> {
    let row = sqlx::query(concat!(
        "SELECT ",
        record_notices!(),
        "e.restricted_at IS NOT NULL AS restricted, ",
        access_revision!("e.id"),
        " FROM ehr e WHERE e.id = $1"
    ))
    .bind(ehr_id)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?;
    row.map(|row| {
        Ok(NamedEhr {
            restricted: row.try_get("restricted")?,
            notices: RecordNotices::read(&row)?,
            access_revision: crate::storage::access_projection::Revision::read(&row)?,
        })
    })
    .transpose()
}

/// The row of the EHR a query names ([`named_ehr`]).
#[derive(Debug)]
pub struct NamedEhr {
    /// Whether the whole EHR is under a restriction of processing.
    pub restricted: bool,
    /// What the row tells of the whole record.
    pub notices: RecordNotices,
    /// The revision of the EHR's access settings row.
    pub access_revision: crate::storage::access_projection::Revision,
}

/// Resolves the EHR's directory slot and its current version metadata.
///
/// One `ehr_folder`⋈`version`⋈`audit` statement, ordered live-first by `rank`,
/// so a read after a logical delete resolves to the deleted version (→ 204)
/// rather than 404, projecting the latest
/// version's `VERSION_TREE_ID` column ints, stored
/// `creating_system_id` and audit `time_committed`; `None` when the EHR
/// indexes no folder hierarchy. No openEHR spec governs the `ehr_folder`
/// schema: our own design.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn directory_current_meta(
    pool: &PgPool,
    ehr_id: EhrId,
) -> Result<Option<CurrentMeta>, StorageError> {
    let row = sqlx::query(
        "SELECT v.vo_id, v.trunk_version, v.branch_number, v.branch_version, \
         v.creating_system_id, a.time_committed \
         FROM ehr_folder f \
         JOIN version v ON v.vo_id = f.vo_id \
         JOIN vo_head h ON h.vo_id = v.vo_id AND h.trunk_head_sys_version = v.sys_version \
         JOIN commit_audit_facts a ON a.id = v.commit_audit_id \
         WHERE f.ehr_id = $1 \
         ORDER BY (v.lifecycle_state = '523'), f.rank \
         LIMIT 1",
    )
    .bind(ehr_id)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?;
    row.as_ref().map(current_meta_row).transpose()
}

/// The in-transaction, row-locked read of the promoted `ehr.is_modifiable`
/// flag — the commit engine's content-write gate.
///
/// The lock serializes the gate against a concurrent `EHR_STATUS` flip (whose
/// own commit updates this row): `FOR SHARE` for a content-only change set
/// (concurrent content commits stay parallel), `FOR NO KEY UPDATE` when the
/// set itself writes an `EHR_STATUS` (taking the exclusive lock up front
/// avoids the share-then-upgrade deadlock). Plain reads are unaffected by
/// either. `None` when the EHR row does not exist. No openEHR spec governs
/// the promoted column or the locking — our own storage design.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_is_modifiable_locked(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    exclusive: bool,
) -> Result<Option<bool>, StorageError> {
    let sql = if exclusive {
        "SELECT is_modifiable FROM ehr WHERE id = $1 FOR NO KEY UPDATE"
    } else {
        "SELECT is_modifiable FROM ehr WHERE id = $1 FOR SHARE"
    };
    Ok(sqlx::query_scalar(sql)
        .bind(ehr_id)
        .fetch_optional(tx)
        .await?)
}

/// Whether an EHR is restricted and the revision of its access settings row;
/// `None` when the EHR does not exist.
pub type Restriction = Option<(bool, crate::storage::access_projection::Revision)>;

/// Whether the EHR `ehr_id` is restricted (`ehr.restricted_at`) and the
/// revision of its access settings row, read on the commit's transaction in
/// one statement; `None` when the EHR does not exist.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn restriction_and_revision(
    tx: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<Restriction, StorageError> {
    let row = sqlx::query(concat!(
        "SELECT e.restricted_at IS NOT NULL AS restricted, ",
        access_revision!("e.id"),
        " FROM ehr e WHERE e.id = $1"
    ))
    .bind(ehr_id)
    .fetch_optional(&mut *tx)
    .await?;
    row.map(|row| {
        Ok((
            row.try_get("restricted")?,
            crate::storage::access_projection::Revision::read(&row)?,
        ))
    })
    .transpose()
}

/// Whether the EHR row exists.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_exists<'e>(
    executor: impl PgExecutor<'e>,
    ehr_id: EhrId,
) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ehr WHERE id = $1)")
            .bind(ehr_id)
            .fetch_one(executor)
            .await?,
    )
}

/// The EHR-existence gate every EHR-scoped call runs: a `404` naming the EHR
/// when its row does not exist (ITS-REST `404_unknown_ehr_id`).
///
/// # Errors
/// [`ServiceError::NotFound`] of kind [`Missing::Ehr`] when the EHR does not
/// exist; [`ServiceError::Storage`] when the read fails.
pub async fn require_ehr<'e>(
    executor: impl PgExecutor<'e>,
    ehr_id: EhrId,
) -> Result<(), ServiceError> {
    if ehr_exists(executor, ehr_id).await? {
        Ok(())
    } else {
        Err(ServiceError::not_found(
            Missing::Ehr,
            format!("EHR {ehr_id}"),
        ))
    }
}

/// [`require_ehr`] of an EHR whose data the call processes.
///
/// A whole EHR under a restriction of processing refuses it, since GDPR Art. 18(2) leaves storage
/// as the only processing (`docs/law/eu/gdpr/text.html`). No openEHR spec
/// governs restriction: our own design/extension.
///
/// # Errors
/// As [`require_ehr`]; [`ServiceError::Restricted`] for a restricted EHR.
pub async fn require_processable_ehr<'e>(
    executor: impl PgExecutor<'e>,
    ehr_id: EhrId,
) -> Result<(), ServiceError> {
    let restricted: Option<bool> =
        sqlx::query_scalar("SELECT restricted_at IS NOT NULL FROM ehr WHERE id = $1")
            .bind(ehr_id)
            .fetch_optional(executor)
            .await
            .map_err(StorageError::from)?;
    match restricted {
        Some(false) => Ok(()),
        Some(true) => Err(ServiceError::restricted(&format!("EHR {ehr_id}"))),
        None => Err(ServiceError::not_found(
            Missing::Ehr,
            format!("EHR {ehr_id}"),
        )),
    }
}

/// The EHRs whose promoted subject id is `subject_id`, one for each namespace
/// that issued it (`uq_ehr_subject`), by EHR id.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_ids_by_subject_id(
    pool: &PgPool,
    subject_id: &str,
) -> Result<Vec<EhrId>, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT id FROM ehr WHERE subject_id = $1 ORDER BY id")
            .bind(subject_id)
            .fetch_all(&mut *acquire(pool).await?)
            .await?,
    )
}

/// The promoted `ehr` columns an `EHR_STATUS` determines.
#[derive(Debug, Clone, Copy)]
pub struct PromotedColumns<'a> {
    /// The subject's `external_ref.id.value`.
    pub subject_id: Option<&'a str>,
    /// The subject's `external_ref.namespace`.
    pub subject_namespace: Option<&'a str>,
    /// Whether the status states no subject, which leaves the EHR's as it
    /// stands, with its digest.
    pub keeps_subject: bool,
    /// `EHR_STATUS.is_queryable`; `None` leaves the EHR's as it stands.
    pub is_queryable: Option<bool>,
    /// `EHR_STATUS.is_modifiable`; `None` leaves the EHR's as it stands.
    pub is_modifiable: Option<bool>,
    /// The SHA-256 digest of the subject reference the care projection is
    /// matched by (`clinical/0009_baseline_access.sql`); `None` without a subject.
    pub subject_digest: Option<&'a [u8]>,
}

/// Write the promoted `ehr` columns of `ehr_id` on the status commit's
/// transaction.
///
/// # Errors
/// [`StorageError::SubjectInUse`] when another EHR already holds the subject
/// (`uq_ehr_subject`); [`StorageError::Database`] on any other failure.
pub async fn update_promoted_columns(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    columns: PromotedColumns<'_>,
) -> Result<(), StorageError> {
    // NOTE: our own design (#5513, #6238), a changed subject, namespace or id, notifies
    // every replica's copy of the EHR's access facts, whose care relationships are its subject's.
    sqlx::query(
        "WITH changed AS (UPDATE ehr SET \
         subject_id = CASE WHEN $8 THEN subject_id ELSE $2 END, \
         subject_namespace = CASE WHEN $8 THEN subject_namespace ELSE $3 END, \
         is_queryable = COALESCE($4, is_queryable), \
         is_modifiable = COALESCE($5, is_modifiable), \
         subject_digest = CASE WHEN $8 THEN subject_digest ELSE $7 END WHERE id = $1 \
         RETURNING (OLD.subject_namespace, OLD.subject_id) \
                   IS DISTINCT FROM (NEW.subject_namespace, NEW.subject_id) AS moved) \
         SELECT pg_notify($6, $1::text) FROM changed WHERE moved",
    )
    .bind(ehr_id)
    .bind(columns.subject_id)
    .bind(columns.subject_namespace)
    .bind(columns.is_queryable)
    .bind(columns.is_modifiable)
    .bind(crate::storage::access_projection::CHANNEL)
    .bind(columns.subject_digest)
    .bind(columns.keeps_subject)
    .execute(tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.constraint() == Some("uq_ehr_subject") => {
            StorageError::SubjectInUse(
                columns.subject_id.unwrap_or("?").to_owned(),
                columns.subject_namespace.unwrap_or("?").to_owned(),
            )
        }
        _ => StorageError::Database(e),
    })?;
    Ok(())
}

/// Insert the bare `ehr` row of an imported EHR, with no `EHR_STATUS`;
/// `false`, with nothing written, when the id is already taken.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn insert_bare_ehr(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    system_id: &str,
) -> Result<bool, StorageError> {
    let inserted =
        sqlx::query("INSERT INTO ehr (id, system_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(ehr_id)
            .bind(system_id)
            .execute(tx)
            .await?
            .rows_affected();
    Ok(inserted > 0)
}

/// The ids of `ids` that name an EHR of this store.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn existing_ehr_ids(pool: &PgPool, ids: &[EhrId]) -> Result<Vec<EhrId>, StorageError> {
    Ok(sqlx::query_scalar("SELECT id FROM ehr WHERE id = ANY($1)")
        .bind(ids)
        .fetch_all(&mut *acquire(pool).await?)
        .await?)
}
