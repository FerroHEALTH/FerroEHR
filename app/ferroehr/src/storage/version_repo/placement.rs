// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version-tree placement reads: the next storage commit ordinal, the
//! transaction timestamp, and the next branch number at a fork point.
//!
//! No openEHR spec governs the SQL — our own design; the version tree
//! realized is RM common master06 §The 'Virtual Version Tree'.

use sqlx::{PgConnection, Row};

use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::storage::stored_text::body_of;

/// The preceding lineage-tip row read for the version-tree placement
/// decision: the addressed version (`expected = Some((t, b, v))`) or the
/// one the head row names (`expected = None`).
#[derive(Debug, Clone)]
pub struct TipRow {
    /// The owning EHR, or `None` for a demographic versioned object.
    pub ehr_id: Option<EhrId>,
    /// The `version.kind` discriminator text.
    pub kind: String,
    /// The per-object storage commit ordinal — NOT the wire version number.
    pub sys_version: i32,
    /// `VERSION_TREE_ID` first part.
    pub trunk_version: i32,
    /// `VERSION_TREE_ID` second part; `0` on a trunk row.
    pub branch_number: i32,
    /// `VERSION_TREE_ID` third part; `0` on a trunk row.
    pub branch_version: i32,
    /// The version's immutable `creating_system_id`.
    pub creating_system_id: String,
    /// The `version_lifecycle_state` numeric code.
    pub lifecycle_state: String,
    /// The tip's commit instant (`version.committed_at`).
    pub committed_at: jiff::Timestamp,
    /// The tip's `content_digest`; `None` on a logical delete, which is
    /// never shared.
    pub content_digest: Option<Vec<u8>>,
    /// The version whose node rows hold the tip's content: its own, or the
    /// one it shares (`version.content_key`, #4415).
    pub content_key: i32,
    /// Whether the version was copied from another system (an
    /// `IMPORTED_VERSION`, RM common master06 §Copying).
    pub imported: bool,
    /// Whether this version is still the tip of its own line: no later commit
    /// ordinal exists on the trunk, or on the same branch of the same fork (RM
    /// common master06 §The 'Virtual Version Tree').
    pub open: bool,
}

/// Decode the tip columns of a placement row, `None` when the object has no
/// version yet; `open` says whether the tip is still that of its lineage.
pub(crate) fn tip_from_row(
    row: &sqlx::postgres::PgRow,
    open: bool,
) -> Result<Option<TipRow>, StorageError> {
    let Some(kind) = row.try_get::<Option<String>, _>("kind")? else {
        return Ok(None);
    };
    Ok(Some(TipRow {
        ehr_id: row.try_get("ehr_id")?,
        kind,
        sys_version: row.try_get("sys_version")?,
        trunk_version: row.try_get("trunk_version")?,
        branch_number: row.try_get("branch_number")?,
        branch_version: row.try_get("branch_version")?,
        creating_system_id: row.try_get("creating_system_id")?,
        lifecycle_state: row.try_get("lifecycle_state")?,
        committed_at: row
            .try_get::<jiff_sqlx::Timestamp, _>("tip_committed_at")?
            .to_jiff(),
        content_digest: row.try_get("content_digest")?,
        content_key: row.try_get("content_key")?,
        imported: row.try_get("imported")?,
        open,
    }))
}

/// The merged placement read ([`next_placement`]).
#[derive(Debug)]
pub struct Placement {
    /// The preceding lineage tip, when the object has one.
    pub tip: Option<TipRow>,
    /// The next storage commit ordinal (`MAX(sys_version) + 1`).
    pub next_ordinal: i32,
    /// The transaction timestamp — the commit instant every row of this
    /// transaction stamps.
    pub now: jiff::Timestamp,
}

/// The leading data-modifying CTEs that bring an archived object back to the
/// hot tier before a write lands on it.
///
/// One `UPDATE` of the partition key per relation set: the attestation rows
/// follow their version rows through the foreign key's `ON UPDATE CASCADE`,
/// and the node rows, which have no foreign key (#5969), are moved by name.
/// Every statement matches nothing in the common unarchived case.
macro_rules! thaw_cte {
    () => {
        concat!(
            "WITH tv AS (UPDATE version SET tier = 'hot' ",
            "            WHERE vo_id = $1 AND tier = 'cold'), ",
            "tn AS (UPDATE node SET tier = 'hot' WHERE tier = 'cold' AND vo_id = $1), ",
            "th AS (UPDATE vo_head SET tier = 'hot', archived_at = NULL, archive_reason = NULL ",
            "       WHERE vo_id = $1 AND tier = 'cold'), "
        )
    };
}

/// Whether the row `t` is still the tip of its own lineage.
///
/// The store is append-only, so there is no open-ended validity interval to
/// test: a version is superseded exactly when a later commit ordinal exists on
/// its line, the trunk or one branch of one fork (RM common master06 §The
/// 'Virtual Version Tree'). Two systems can each have a branch of one number at
/// one fork, told apart by the id that created them (§Distributed Versioning);
/// the versions committed here are one line whatever id this system had (§Moving
/// Version Containers).
macro_rules! is_lineage_tip {
    () => {
        "NOT EXISTS (SELECT 1 FROM src s \
         WHERE s.branch_number = t.branch_number AND s.sys_version > t.sys_version \
           AND (t.branch_number = 0 \
                OR (s.trunk_version = t.trunk_version \
                    AND (lower(s.creating_system_id) = lower(t.creating_system_id) \
                         OR NOT (s.imported OR t.imported)))))"
    };
}

/// The version-tree placement read in one statement, the thaw included.
///
/// Returns the preceding lineage tip (the version `expected` names, or the one
/// the head row names), the next commit ordinal, and the transaction timestamp,
/// which every row of the transaction stamps, so the signature over
/// `time_committed` is computed before any insert (RM common master06
/// §Digital Signature). The leading CTEs move archived rows back to the hot
/// tier, so a version never lands beside cold predecessors; the reads see
/// both tiers through the partitioned parent.
///
/// `expected` is a place in the version tree and `system` the one that created the
/// version there. Two systems may each hold a branch version of one number (RM
/// common master06 §Distributed Versioning); without a system any of them is read,
/// which names one version on the trunk alone.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn next_placement(
    tx: &mut PgConnection,
    vo_id: VoId,
    expected: Option<(i32, i32, i32)>,
    system: Option<&str>,
) -> Result<Placement, StorageError> {
    macro_rules! placement_select {
        ($tip_where:literal) => {
            concat!(
                thaw_cte!(),
                "src AS (SELECT vo_id, ehr_id, kind, sys_version, trunk_version, branch_number, ",
                "               branch_version, creating_system_id, lifecycle_state, committed_at, ",
                "               content_digest, content_key, wrapped_original IS NOT NULL AS imported ",
                "        FROM version WHERE vo_id = $1) ",
                "SELECT o.next_ordinal, now() AS ts, tip.ehr_id, tip.kind, tip.sys_version, ",
                "tip.trunk_version, tip.branch_number, tip.branch_version, ",
                "tip.creating_system_id, tip.lifecycle_state, tip.open, ",
                "tip.committed_at AS tip_committed_at, tip.content_digest, tip.content_key, tip.imported ",
                "FROM (SELECT (COALESCE(MAX(sys_version), 0) + 1)::int AS next_ordinal ",
                "      FROM src) o ",
                "LEFT JOIN LATERAL ( ",
                "    SELECT t.ehr_id, t.kind, t.sys_version, t.trunk_version, ",
                "           t.branch_number, t.branch_version, t.creating_system_id, ",
                "           t.lifecycle_state, t.committed_at, t.content_digest, t.content_key, t.imported, ",
                is_lineage_tip!(),
                " AS open ",
                "    FROM src t WHERE ",
                $tip_where,
                ") tip ON true"
            )
        };
    }
    let row = match expected {
        None => {
            sqlx::query(placement_select!(
                "t.sys_version = (SELECT h.trunk_head_sys_version FROM vo_head h \
                                  WHERE h.vo_id = $1) "
            ))
            .bind(vo_id)
            .fetch_one(&mut *tx)
            .await?
        }
        Some((t, b, v)) => {
            sqlx::query(placement_select!(
                "t.trunk_version = $2 AND t.branch_number = $3 \
                 AND t.branch_version = $4 \
                 AND ($5::text IS NULL OR lower(t.creating_system_id) = lower($5)) "
            ))
            .bind(vo_id)
            .bind(t)
            .bind(b)
            .bind(v)
            .bind(system)
            .fetch_one(&mut *tx)
            .await?
        }
    };
    let open = row.try_get::<Option<bool>, _>("open")?.unwrap_or(false);
    let tip = tip_from_row(&row, open)?;
    Ok(Placement {
        tip,
        next_ordinal: row.try_get("next_ordinal")?,
        now: row.try_get::<jiff_sqlx::Timestamp, _>("ts")?.to_jiff(),
    })
}

/// The `_type` of the committer `PARTY_PROXY` of the version of `vo_id` at the
/// ordinal `sys_version`, with the id its `external_ref` names, or `None` when no
/// such version exists.
///
/// No openEHR spec governs the SQL — our own design; the committer is
/// `AUDIT_DETAILS.committer` (RM common master04 §Audit Details).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn committer_of(
    tx: &mut PgConnection,
    vo_id: VoId,
    sys_version: i32,
) -> Result<Option<(Option<String>, Option<String>)>, StorageError> {
    Ok(sqlx::query_as(
        "SELECT a.committer ->> '_type', a.committer -> 'external_ref' -> 'id' ->> 'value' \
         FROM version v \
         JOIN commit_audit a ON a.id = v.commit_audit_id \
         WHERE v.vo_id = $1 AND v.sys_version = $2",
    )
    .bind(vo_id)
    .bind(sys_version)
    .fetch_optional(&mut *tx)
    .await?)
}

/// The committer of the version of `vo_id` at the ordinal `sys_version`, as its stored
/// JSON text, or `None` when no such version exists.
///
/// No openEHR spec governs the SQL: our own design, as for [`committer_of`].
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn committer_party_of(
    tx: &mut PgConnection,
    vo_id: VoId,
    sys_version: i32,
) -> Result<Option<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT a.committer::text \
         FROM version v \
         JOIN commit_audit a ON a.id = v.commit_audit_id \
         WHERE v.vo_id = $1 AND v.sys_version = $2",
    )
    .bind(vo_id)
    .bind(sys_version)
    .fetch_optional(&mut *tx)
    .await?)
}

/// The `_type` of the committer of one version of `vo_id`, `None` when it has none such.
///
/// The version is the one `system` created with the trunk and branch numbers `tree`, or
/// with no `system` the latest trunk version.
///
/// No openEHR spec governs the SQL: our own design, as for [`committer_of`].
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn committer_at(
    conn: &mut PgConnection,
    vo_id: VoId,
    system: Option<&str>,
    tree: (i32, i32, i32),
) -> Result<Option<String>, StorageError> {
    let found: Option<Option<String>> = sqlx::query_scalar(
        "SELECT a.committer ->> '_type' \
         FROM vo_head h \
         JOIN version v ON v.vo_id = h.vo_id \
         JOIN commit_audit a ON a.id = v.commit_audit_id \
         WHERE h.vo_id = $1 \
           AND (($2::text IS NULL AND v.sys_version = h.trunk_head_sys_version) \
                OR (v.creating_system_id = $2 AND v.trunk_version = $3 \
                    AND v.branch_number = $4 AND v.branch_version = $5))",
    )
    .bind(vo_id)
    .bind(system)
    .bind(tree.0)
    .bind(tree.1)
    .bind(tree.2)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(found.flatten())
}

/// The `composer` of the COMPOSITION version of `vo_id` at the ordinal
/// `sys_version`, as the canonical JSON text of its stored body, or `None` when no
/// such version holds one.
///
/// No openEHR spec governs the SQL: our own design; the composer is
/// `COMPOSITION.composer` (RM `org.openehr.rm.composition.composition.adoc`).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn composer_of(
    tx: &mut PgConnection,
    vo_id: VoId,
    sys_version: i32,
) -> Result<Option<String>, StorageError> {
    let row = sqlx::query("SELECT body FROM version WHERE vo_id = $1 AND sys_version = $2")
        .bind(vo_id)
        .bind(sys_version)
        .fetch_optional(&mut *tx)
        .await?;
    let Some(text) = row
        .as_ref()
        .map(|row| body_of(row, "body"))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let body: Composed = serde_json::from_str(&text).map_err(StorageError::body_decode)?;
    Ok(body.composer.map(|composer| composer.get().to_owned()))
}

/// The `composer` of a stored COMPOSITION body, kept as its JSON text.
#[derive(serde::Deserialize)]
struct Composed {
    composer: Option<Box<serde_json::value::RawValue>>,
}

/// What a discard of `vo_id` is judged on: the template and the canonical
/// body of its latest version, and the instant its first version was committed.
#[derive(Debug, Clone)]
pub struct Dispensed {
    /// The latest version's template.
    pub template: Option<String>,
    /// The latest version's canonical body, `None` for a deleted head.
    pub body: Option<String>,
    /// When the object's first version was committed.
    pub first_committed: jiff::Timestamp,
}

/// The head of `vo_id` as [`Dispensed`] holds it, or `None` for an unknown
/// object.
///
/// No openEHR spec governs the SQL: our own design.
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn dispensed(
    tx: &mut PgConnection,
    vo_id: VoId,
) -> Result<Option<Dispensed>, StorageError> {
    let row = sqlx::query(
        "SELECT h.template_id, \
                (SELECT v.body FROM version v WHERE v.vo_id = h.vo_id \
                   AND v.sys_version = h.trunk_head_sys_version) AS body, \
                (SELECT min(v.committed_at) FROM version v WHERE v.vo_id = h.vo_id) AS first \
         FROM vo_head h WHERE h.vo_id = $1",
    )
    .bind(vo_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(Dispensed {
        template: row.try_get("template_id")?,
        body: body_of(&row, "body")?,
        first_committed: row.try_get::<jiff_sqlx::Timestamp, _>("first")?.to_jiff(),
    }))
}

/// The transaction timestamp (`now()`), stable for the whole transaction —
/// the commit instant for a create (no placement read exists to carry it).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn tx_now(tx: &mut PgConnection) -> Result<jiff::Timestamp, StorageError> {
    Ok(
        sqlx::query_scalar::<_, jiff_sqlx::Timestamp>("SELECT now()")
            .fetch_one(&mut *tx)
            .await?
            .to_jiff(),
    )
}

/// The next branch number at a trunk fork point (`MAX(branch_number) + 1`
/// among the versions at `trunk_version`).
///
/// # Errors
/// Returns [`StorageError::Database`] on a driver failure.
pub async fn next_branch_number(
    tx: &mut PgConnection,
    vo_id: VoId,
    trunk_version: i32,
) -> Result<i32, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(MAX(branch_number), 0) + 1 FROM version \
         WHERE vo_id = $1 AND trunk_version = $2",
    )
    .bind(vo_id)
    .bind(trunk_version)
    .fetch_one(&mut *tx)
    .await?)
}
