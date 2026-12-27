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

use serde_json::Value;
use sqlx::{PgConnection, PgExecutor, PgPool, Row};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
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

/// The id of the EHR whose promoted subject columns match `(subject_id,
/// namespace)`, or `None`. Served from the unique `ehr.subject_*` columns (one
/// EHR per subject — RM ehr master04 §EHR Status).
///
/// Generic over the executor (the one such read in this module): the subject
/// lookup serves both the pooled `GET /ehr?subject_id` path and the
/// import/archive-load conflict pre-check, which must run on the caller's
/// transaction connection rather than take a second pooled connection while a
/// write transaction is open.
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

/// What the row of an EHR says of the EHR itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EhrState {
    /// The `EHR_STATUS.is_queryable` in force. The current status leaves it
    /// out when it is a draft that does not state it.
    pub is_queryable: bool,
    /// The `EHR_STATUS.is_modifiable` in force, as [`Self::is_queryable`].
    pub is_modifiable: bool,
    /// Since when the EHR is archived, whole or in part. No openEHR spec
    /// governs storage tiering: our own design.
    pub archived_at: Option<jiff::Timestamp>,
}

/// The state of the EHR `ehr_id`; `None` for one that does not exist.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_state(pool: &PgPool, ehr_id: EhrId) -> Result<Option<EhrState>, StorageError> {
    let row: Option<(bool, bool, Option<jiff_sqlx::Timestamp>)> =
        sqlx::query_as("SELECT is_queryable, is_modifiable, archived_at FROM ehr WHERE id = $1")
            .bind(ehr_id)
            .fetch_optional(&mut *acquire(pool).await?)
            .await?;
    Ok(
        row.map(|(is_queryable, is_modifiable, archived_at)| EhrState {
            is_queryable,
            is_modifiable,
            archived_at: archived_at.map(jiff_sqlx::Timestamp::to_jiff),
        }),
    )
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

/// The statement [`ehr_summary_read`] runs, `$head` leading its select list.
// NOTE: our own design (#7721), the `EHR_STATUS` and `EHR_ACCESS` ids come from their head rows,
// which every committed object has, with no read of their versions.
macro_rules! ehr_summary_select {
    ($head:expr) => {
        concat!(
        "SELECT ", $head, "e.system_id, e.time_created, e.restricted_at IS NOT NULL AS restricted, ",
        access_revision!("e.id"),
        ", s.vo_id AS status_vo, a.vo_id AS access_vo, \
                COALESCE(f.folders, ARRAY[]::uuid[]) AS folders, f.folders_changed_at \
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
        folders: row.try_get("folders")?,
        folders_changed_at: row
            .try_get::<Option<jiff_sqlx::Timestamp>, _>("folders_changed_at")?
            .map(jiff_sqlx::Timestamp::to_jiff),
        restricted: row.try_get("restricted")?,
        access_revision: crate::storage::access_projection::Revision::read(&row)?,
    }))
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

/// The content-write pre-checks and the server clock in one round trip.
///
/// Whether the EHR exists, whether it is modifiable, whether it is
/// restricted with its access settings revision, and the database `now()`.
/// The `ehr` row's promoted `is_modifiable` is `None` exactly when the EHR
/// does not exist (RM ehr master04 §EHR Creation, §EHR Active Status). `now`
/// becomes the commit instant of a create that follows, so the database stays
/// the only clock. The probe shape is our own storage design.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn ehr_writability<'e>(
    executor: impl PgExecutor<'e>,
    ehr_id: EhrId,
) -> Result<Writability, StorageError> {
    let row = sqlx::query(concat!(
        "SELECT e.is_modifiable, e.restricted_at IS NOT NULL AS restricted, ",
        access_revision!("e.id"),
        ", now() AS ts FROM (VALUES (1)) AS one (x) LEFT JOIN ehr e ON e.id = $1"
    ))
    .bind(ehr_id)
    .fetch_one(executor)
    .await?;
    let is_modifiable: Option<bool> = row.try_get("is_modifiable")?;
    let restriction = match row.try_get::<Option<bool>, _>("restricted")? {
        Some(restricted) if is_modifiable.is_some() => Some((
            restricted,
            crate::storage::access_projection::Revision::read(&row)?,
        )),
        _ => None,
    };
    Ok(Writability {
        is_modifiable,
        now: row.try_get::<jiff_sqlx::Timestamp, _>("ts")?.to_jiff(),
        restriction,
    })
}

/// What [`ehr_writability`] read of an EHR in one statement (#5775).
#[derive(Debug, Clone)]
pub struct Writability {
    /// The promoted `is_modifiable`; `None` exactly when the EHR does not
    /// exist.
    pub is_modifiable: Option<bool>,
    /// The database transaction timestamp of the read.
    pub now: jiff::Timestamp,
    /// Whether the EHR is restricted and its access settings revision, as
    /// [`restriction_and_revision`] reads them; `None` when it does not exist.
    pub restriction: Restriction,
}

/// Whether an EHR is restricted and the revision of its access settings row;
/// `None` when the EHR does not exist.
pub type Restriction = Option<(bool, crate::storage::access_projection::Revision)>;

/// Which of `roots` exist as versioned objects in `ehr_id`.
///
/// Reads the full physical store (`version`: hot + cold, so an
/// archived target still resolves), in any lifecycle state (a logically
/// deleted object still resolves — its container remains, RM common
/// master06 §Logical Deletion).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn existing_vo_roots<'e>(
    executor: impl PgExecutor<'e>,
    ehr_id: EhrId,
    roots: &[Uuid],
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT vo_id FROM version WHERE ehr_id = $1 AND vo_id = ANY($2)",
    )
    .bind(ehr_id)
    .bind(roots)
    .fetch_all(executor)
    .await?)
}

/// The class of the advisory lock an EHR's writes take before they bring to
/// life what the EHR holds one of, distinct from every other advisory lock
/// class: a transaction takes it by [`hold_one_of_a_kind`], and the one
/// statement of `POST /directory` in its guard.
pub const ONE_OF_A_KIND_LOCK: i32 = 0x0D1E_C7A2;

/// Makes the writes of `ehr_id` that bring to life what an EHR holds one of wait for
/// each other, to the end of the transaction `tx`.
///
/// The statement takes the EHR row before the advisory lock, the order every
/// multi-object writer keeps. No openEHR spec governs how a commit runs
/// against the database: our own design.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn hold_one_of_a_kind(tx: &mut PgConnection, ehr_id: EhrId) -> Result<(), StorageError> {
    sqlx::query(
        "WITH e AS MATERIALIZED (SELECT id FROM ehr WHERE id = $2 FOR SHARE) \
         SELECT pg_advisory_xact_lock($1, hashtext(e.id::text)) FROM e",
    )
    .bind(ONE_OF_A_KIND_LOCK)
    .bind(ehr_id)
    .execute(tx)
    .await?;
    Ok(())
}

/// An object whose like the EHR already holds ([`second_of_a_kind`]).
#[derive(sqlx::FromRow)]
pub struct Second {
    /// The object.
    pub vo_id: VoId,
    /// The kind of the versioned object.
    pub kind: String,
    /// The template a COMPOSITION was committed against.
    pub template_id: Option<String>,
    /// The archetype of the root node.
    pub archetype: Option<String>,
    /// The name of the root node.
    pub name: Option<String>,
}

impl std::fmt::Debug for Second {
    // The name and the template are the record's own words, so neither is shown.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Second")
            .field("vo_id", &self.vo_id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The last of the objects `alive` the EHR holds a second live one of, read
/// on the transaction `tx` that brought them to life.
///
/// A FOLDER hierarchy is one of its root, the pair of archetype and name
/// (RM common, the name predicate tells siblings of one archetype apart). A
/// COMPOSITION of the category `persistent` is one of its template. An object
/// deleted earlier in `tx` is not live. The heads of the EHR are found by its
/// key and their root nodes by theirs, so an archived object costs no scan.
/// Meant to run under [`hold_one_of_a_kind`].
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn second_of_a_kind(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    alive: &[VoId],
    persistent: &str,
) -> Result<Option<Second>, StorageError> {
    Ok(sqlx::query_as(
        "WITH made AS ( \
           SELECT h.vo_id, h.kind, h.template_id, n.name, \
                  COALESCE(n.data->>'archetype_node_id', \
                           ext.node_archetype_node_id(n.archetype, n.rm_version)) AS archetype, \
                  n.data #>> '{category,defining_code,code_string}' AS category \
           FROM vo_head h \
           JOIN node n ON n.tier = h.tier AND n.vo_id = h.vo_id \
             AND n.sys_version = h.trunk_head_content_key AND n.num = 0 \
           WHERE h.vo_id = ANY($2) AND h.lifecycle_state <> '523') \
         SELECT m.vo_id, m.kind, m.template_id, m.archetype, m.name FROM made m \
         WHERE (m.kind = 'FOLDER' AND EXISTS ( \
             SELECT 1 FROM ehr_folder f \
             JOIN vo_head h ON h.vo_id = f.vo_id \
             JOIN node n ON n.tier = h.tier AND n.vo_id = h.vo_id \
               AND n.sys_version = h.trunk_head_content_key AND n.num = 0 \
             WHERE f.ehr_id = $1 AND f.vo_id <> m.vo_id AND h.lifecycle_state <> '523' \
               AND n.name = m.name \
               AND COALESCE(n.data->>'archetype_node_id', \
                            ext.node_archetype_node_id(n.archetype, n.rm_version)) \
                   = m.archetype)) \
            OR (m.kind = 'COMPOSITION' AND m.category = $3 AND EXISTS ( \
             SELECT 1 FROM vo_head h \
             JOIN node n ON n.tier = h.tier AND n.vo_id = h.vo_id \
               AND n.sys_version = h.trunk_head_content_key AND n.num = 0 \
             WHERE h.ehr_id = $1 AND h.kind = 'COMPOSITION' AND h.vo_id <> m.vo_id \
               AND h.lifecycle_state <> '523' AND h.template_id = m.template_id \
               AND n.data #>> '{category,defining_code,code_string}' = $3)) \
         ORDER BY array_position($2, m.vo_id) DESC LIMIT 1",
    )
    .bind(ehr_id)
    .bind(alive)
    .bind(persistent)
    .fetch_optional(tx)
    .await?)
}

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
        "WITH changed AS (UPDATE ehr SET subject_id = $2, subject_namespace = $3, \
         is_queryable = COALESCE($4, is_queryable), \
         is_modifiable = COALESCE($5, is_modifiable), subject_digest = $7 WHERE id = $1 \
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
