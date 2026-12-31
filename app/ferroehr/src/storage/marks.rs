// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The legal marks storage carries beside the clinical content: restriction of
//! processing, the research objection, and the retention register.
//!
//! **No openEHR spec governs any of this — our own design/extension.** The RM
//! offers nothing that could stand in: `EHR_STATUS.is_queryable` limits
//! population queries and nothing else (RM ehr `master04-ehr_package.adoc` §EHR
//! Status), `EHR_ACCESS` is the RM's gateway for access decisions rather than a
//! per-object mark (§EHR Access), and content is indelible (RM common
//! `master06-change_control_package.adoc` §Logical Deletion), so a retention
//! period can never become a deletion timer here.
//!
//! Three registers and the marks they drive:
//!
//! - `restriction` records who asked, on what ground and when, and a lift is a
//!   second act on the same row rather than an erasure of it — GDPR Art. 18(3)
//!   asks that the subject "be informed by the controller before the
//!   restriction of processing is lifted", which needs the sequence to survive
//!   (`docs/law/eu/gdpr/text.html`). `vo_head.restricted_at` and
//!   `ehr.restricted_at` are the denormalised marks every read path filters on,
//!   recomputed from the register by [`refresh_restriction_marks`] so a
//!   whole-EHR lift cannot silently drop a per-object restriction that was
//!   placed separately.
//! - `ehr.research_objected_at` / `ehr.research_objection_ground` carry the
//!   Art. 21(6) objection at EHR grain.
//! - `ehr.hidden_at` is since when either of the two hides the EHR without a
//!   break, which the change feed goes by (`extensions::outbox::lifted`).
//! - `retention_policy` / `retention_anchor` and the `retention_due` view hold
//!   the periods, their citations, and what has fallen due — a list, never a
//!   disposal. The register covers EHR content only: an access-log entry
//!   states its own period and is replaced by its tombstone when it ends
//!   ([`crate::access_log::retention`], [`crate::access_log::expiry`]).

use sqlx::Connection as _;
use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;

/// One row of the restriction register.
#[derive(Debug, Clone)]
pub struct RestrictionRow {
    /// The register row id.
    pub id: Uuid,
    /// The EHR the restriction was requested for.
    pub ehr_id: EhrId,
    /// The restricted versioned object, or `None` for the whole EHR.
    pub vo_id: Option<VoId>,
    /// The GDPR Art. 18(1) point, or `national`.
    pub ground: String,
    /// When the restriction was requested.
    pub requested_at: jiff::Timestamp,
    /// When it was lifted, or `None` while it is in force.
    pub lifted_at: Option<jiff::Timestamp>,
    /// The controller's free-text note.
    pub note: Option<String>,
}

/// One retention period in the register.
#[derive(Debug, Clone)]
pub struct RetentionPolicyRow {
    /// The content category the period applies to.
    pub kind: String,
    /// The ISO 3166-1 alpha-2 jurisdiction whose rule it is.
    pub jurisdiction: String,
    /// The period, as PostgreSQL renders the `interval`.
    pub period: String,
    /// What the period is measured from.
    pub anchor: String,
    /// The legal citation the period rests on.
    pub source: String,
    /// The EHDS priority category the period is keyed on, or `None` for every
    /// object of the kind (Annex II 3.4).
    pub category: Option<String>,
    /// The registered origin the period is keyed on, or `None` for every
    /// origin (Annex II 3.4).
    pub origin: Option<String>,
}

/// One EHR whose retention period has run.
#[derive(Debug, Clone)]
pub struct RetentionDueRow {
    /// The EHR that is due.
    pub ehr_id: EhrId,
    /// The jurisdiction whose period ran out.
    pub jurisdiction: String,
    /// The content category the period covers.
    pub kind: String,
    /// The legal citation the period rests on.
    pub source: String,
    /// When the period ran out.
    pub due_at: jiff::Timestamp,
    /// Objects of that category carrying no per-object hold.
    pub objects_due: i64,
    /// Objects exempted by a per-object hold (`vo_head.retention_hold_at`).
    pub objects_held: i64,
    /// The EHDS priority category the period is keyed on, or `None` for every
    /// object of the kind.
    pub category: Option<String>,
    /// The registered origin the period is keyed on, or `None` for every
    /// origin.
    pub origin: Option<String>,
}

/// The research objection one EHR carries.
#[derive(Debug, Clone, Default)]
pub struct ResearchObjectionRow {
    /// When the subject objected, or `None` while no objection is recorded.
    pub objected_at: Option<jiff::Timestamp>,
    /// The controller's Art. 21(6) override ground, or `None` while the
    /// objection stands unoverridden.
    pub ground: Option<String>,
}

/// The retention facts of one EHR: its jurisdiction, its anchor and an
/// EHR-wide hold.
#[derive(Debug, Clone)]
pub struct RetentionAnchorRow {
    /// The ISO 3166-1 alpha-2 jurisdiction whose periods apply.
    pub jurisdiction: String,
    /// The anchor event, once known.
    pub anchored_at: Option<jiff::Timestamp>,
    /// When an EHR-wide hold was placed, or `None` without one.
    pub hold_at: Option<jiff::Timestamp>,
    /// The ground of that hold.
    pub hold_ground: Option<String>,
}

/// One versioned object held from disposal.
#[derive(Debug, Clone)]
pub struct RetentionHoldRow {
    /// The held versioned object.
    pub vo_id: VoId,
    /// When the hold was placed.
    pub held_at: jiff::Timestamp,
}

/// The marks one EHR carries, as one read.
#[derive(Debug, Clone, Copy, Default)]
pub struct EhrMarks {
    /// Whether the whole EHR is under restriction of processing.
    pub restricted: bool,
    /// Whether an unoverridden research objection stands for this EHR.
    pub research_objected: bool,
}

// ── restriction ──────────────────────────────────────────────────────────────

/// Append a restriction to the register and refresh the marks it implies.
///
/// `vo_id = None` restricts the whole EHR. The call is not idempotent by
/// design: each request is its own evidence row, and two grounds may stand at
/// once (Art. 18(1) lists four independent ones).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, including the `ground` CHECK
/// refusing a ground outside the closed list and the foreign key refusing an
/// unknown EHR.
pub async fn record_restriction(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    vo_id: Option<VoId>,
    ground: &str,
    note: Option<&str>,
) -> Result<Uuid, StorageError> {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO restriction (ehr_id, vo_id, ground, note) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(ehr_id)
    .bind(vo_id)
    .bind(ground)
    .bind(note)
    .fetch_one(&mut *tx)
    .await?;
    refresh_restriction_marks(tx, ehr_id).await?;
    Ok(id)
}

/// Writes `row` into the register under its own id, or its lift when the register
/// holds it, and refreshes the marks: how a restored store gets back a request it
/// lost (#8361).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn put_restriction(
    tx: &mut PgConnection,
    row: &RestrictionRow,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO restriction (id, ehr_id, vo_id, ground, requested_at, lifted_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (id) DO UPDATE SET lifted_at = excluded.lifted_at",
    )
    .bind(row.id)
    .bind(row.ehr_id)
    .bind(row.vo_id)
    .bind(&row.ground)
    .bind(jiff_sqlx::Timestamp::from(row.requested_at))
    .bind(row.lifted_at.map(jiff_sqlx::Timestamp::from))
    .execute(&mut *tx)
    .await?;
    refresh_restriction_marks(tx, row.ehr_id).await
}

/// Lift every in-force restriction of `ehr_id` at the given grain and refresh
/// the marks. Returns how many register rows were lifted.
///
/// `vo_id = None` lifts the whole-EHR restrictions only; a per-object
/// restriction placed separately survives, which is why the marks are
/// recomputed rather than cleared.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn lift_restriction(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    vo_id: Option<VoId>,
) -> Result<u64, StorageError> {
    let lifted = sqlx::query(
        "UPDATE restriction SET lifted_at = now() \
         WHERE ehr_id = $1 AND vo_id IS NOT DISTINCT FROM $2 AND lifted_at IS NULL",
    )
    .bind(ehr_id)
    .bind(vo_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    refresh_restriction_marks(tx, ehr_id).await?;
    Ok(lifted)
}

/// Recompute `ehr.restricted_at` and every `vo_head.restricted_at` of one EHR
/// from the register.
///
/// Derived rather than assigned: the mark of an object is the earliest in-force
/// request that reaches it, whether it named the object or the whole EHR. That
/// makes set and lift idempotent and makes a whole-EHR lift unable to drop a
/// per-object restriction standing beside it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn refresh_restriction_marks(
    tx: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE ehr SET restricted_at = (\
             SELECT min(r.requested_at) FROM restriction r \
              WHERE r.ehr_id = $1 AND r.vo_id IS NULL AND r.lifted_at IS NULL) \
         WHERE id = $1",
    )
    .bind(ehr_id)
    .execute(&mut *tx)
    .await?;
    refresh_hidden_at(tx, ehr_id).await?;
    sqlx::query(
        "UPDATE vo_head h SET restricted_at = (\
             SELECT min(r.requested_at) FROM restriction r \
              WHERE r.ehr_id = $1 AND r.lifted_at IS NULL \
                AND (r.vo_id IS NULL OR r.vo_id = h.vo_id)) \
         WHERE h.ehr_id = $1",
    )
    .bind(ehr_id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Takes the restriction marks off the rows a write of an `EHR_STATUS` or `EHR_ACCESS` asks.
///
/// The replay after a restore writes both. The register keeps each restriction, and
/// [`refresh_restriction_marks`] computes the marks from it again.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn set_marks_aside(conn: &mut PgConnection, ehr_id: EhrId) -> Result<(), StorageError> {
    // NOTE: our own design (#5762), the replay records its act around both writes.
    sqlx::query(
        "WITH e AS (UPDATE ehr SET restricted_at = NULL \
                     WHERE id = $1 AND restricted_at IS NOT NULL) \
         UPDATE vo_head SET restricted_at = NULL WHERE ehr_id = $1 \
            AND kind IN ('EHR_STATUS', 'EHR_ACCESS') AND restricted_at IS NOT NULL",
    )
    .bind(ehr_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// Recompute `ehr.hidden_at` from the marks of the EHR, whose row `tx` has
/// written: since when one of them hides it, or `NULL`.
///
/// The clock is read here and not at the start of the transaction, which may
/// have waited for a lift of the same EHR that readers were served after.
async fn refresh_hidden_at(tx: &mut PgConnection, ehr_id: EhrId) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE ehr SET hidden_at = CASE WHEN restricted_at IS NOT NULL \
             OR (research_objected_at IS NOT NULL AND research_objection_ground IS NULL) \
             THEN coalesce(hidden_at, clock_timestamp()) END \
         WHERE id = $1",
    )
    .bind(ehr_id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Whether `ehr_id` is an erased EHR a replay after a restore holds until a person closed
/// its act (`withdrawal.held`).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn held_by_a_replay(pool: &PgPool, ehr_id: EhrId) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM withdrawal WHERE object_id = $1 AND held AND owed)",
    )
    .bind(ehr_id)
    .fetch_one(&mut *acquire(pool).await?)
    .await?)
}

/// The register rows of one EHR, newest request first.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn restrictions(
    pool: &PgPool,
    ehr_id: EhrId,
) -> Result<Vec<RestrictionRow>, StorageError> {
    let rows = sqlx::query(
        "SELECT id, ehr_id, vo_id, ground, requested_at, lifted_at, note \
         FROM restriction WHERE ehr_id = $1 ORDER BY requested_at DESC, id DESC",
    )
    .bind(ehr_id)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(RestrictionRow {
                id: row.try_get("id")?,
                ehr_id: row.try_get("ehr_id")?,
                vo_id: row.try_get("vo_id")?,
                ground: row.try_get("ground")?,
                requested_at: row
                    .try_get::<jiff_sqlx::Timestamp, _>("requested_at")?
                    .to_jiff(),
                lifted_at: row
                    .try_get::<Option<jiff_sqlx::Timestamp>, _>("lifted_at")?
                    .map(jiff_sqlx::Timestamp::to_jiff),
                note: row.try_get("note")?,
            })
        })
        .collect()
}

/// Whether a versioned object carries a restriction mark, without reading it.
///
/// The write guard's question: a write to a restricted object is refused,
/// because Art. 18(2) leaves storage as the only processing the restriction
/// admits.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn is_restricted(tx: &mut PgConnection, vo_id: VoId) -> Result<bool, StorageError> {
    let restricted: Option<bool> =
        sqlx::query_scalar("SELECT restricted_at IS NOT NULL FROM vo_head WHERE vo_id = $1")
            .bind(vo_id)
            .fetch_optional(&mut *tx)
            .await?;
    Ok(restricted.unwrap_or(false))
}

/// The objects of `among` that carry a restriction mark ([`is_restricted`]).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn restricted_among(
    conn: &mut PgConnection,
    among: &[VoId],
) -> Result<Vec<VoId>, StorageError> {
    let ids: Vec<Uuid> = among.iter().map(|id| id.0).collect();
    let restricted: Vec<Uuid> = sqlx::query_scalar(
        "SELECT vo_id FROM vo_head WHERE vo_id = ANY($1) AND restricted_at IS NOT NULL",
    )
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok(restricted.into_iter().map(VoId).collect())
}

// ── the research objection ───────────────────────────────────────────────────

/// Record the subject's objection to research processing, or the controller's
/// override of one.
///
/// `ground = None` places the objection; `ground = Some(...)` records the
/// Art. 21(6) public-interest ground that overrides it, which leaves the
/// objection instant in place so the sequence stays readable.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn set_research_objection(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    ground: Option<&str>,
) -> Result<bool, StorageError> {
    let updated = sqlx::query(
        "UPDATE ehr SET research_objected_at = coalesce(research_objected_at, now()), \
                        research_objection_ground = $2 \
         WHERE id = $1",
    )
    .bind(ehr_id)
    .bind(ground)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    refresh_hidden_at(tx, ehr_id).await?;
    Ok(updated > 0)
}

/// Withdraw the objection entirely: the subject asked for it and then did not.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn clear_research_objection(
    tx: &mut PgConnection,
    ehr_id: EhrId,
) -> Result<bool, StorageError> {
    let updated = sqlx::query(
        "UPDATE ehr SET research_objected_at = NULL, research_objection_ground = NULL \
         WHERE id = $1",
    )
    .bind(ehr_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    refresh_hidden_at(tx, ehr_id).await?;
    Ok(updated > 0)
}

/// The research objection of one EHR; the default when the EHR carries
/// none.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn research_objection(
    pool: &PgPool,
    ehr_id: EhrId,
) -> Result<ResearchObjectionRow, StorageError> {
    let row = sqlx::query(
        "SELECT research_objected_at, research_objection_ground FROM ehr WHERE id = $1",
    )
    .bind(ehr_id)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?;
    row.as_ref()
        .map(|row| {
            Ok(ResearchObjectionRow {
                objected_at: row
                    .try_get::<Option<jiff_sqlx::Timestamp>, _>("research_objected_at")?
                    .map(jiff_sqlx::Timestamp::to_jiff),
                ground: row.try_get("research_objection_ground")?,
            })
        })
        .transpose()
        .map(Option::unwrap_or_default)
}

/// The marks one EHR carries, or `None` when the EHR does not exist.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn ehr_marks(pool: &PgPool, ehr_id: EhrId) -> Result<Option<EhrMarks>, StorageError> {
    let row = sqlx::query(
        "SELECT restricted_at IS NOT NULL AS restricted, \
                (research_objected_at IS NOT NULL AND research_objection_ground IS NULL) \
                    AS objected \
         FROM ehr WHERE id = $1",
    )
    .bind(ehr_id)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?;
    row.as_ref()
        .map(|row| {
            Ok(EhrMarks {
                restricted: row.try_get("restricted")?,
                research_objected: row.try_get("objected")?,
            })
        })
        .transpose()
}

// ── retention ────────────────────────────────────────────────────────────────

/// One retention period as the register declares it.
///
/// The content kind and jurisdiction it applies to, the optional EHDS category
/// and origin it is keyed on (Annex II 3.4), the period, what it runs from, and
/// its citation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionPeriod<'a> {
    /// The RM kind (`EHR`, `COMPOSITION`, ...).
    pub kind: &'a str,
    /// The ISO 3166-1 alpha-2 jurisdiction whose rule it is.
    pub jurisdiction: &'a str,
    /// The EHDS category, as its `<system>|<code>` token or `none`; `None` for
    /// every object of the kind.
    pub category: Option<&'a str>,
    /// The registered origin ([`crate::origins`]); `None` for every origin.
    pub origin: Option<&'a str>,
    /// The period, as a PostgreSQL `interval`.
    pub period: &'a str,
    /// What the period is measured from.
    pub anchor: &'a str,
    /// The legal citation the period rests on.
    pub source: &'a str,
}

/// Declare (or re-declare) the retention period of one content kind in one
/// jurisdiction, optionally keyed on one EHDS category and one registered
/// origin (Annex II 3.4).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, including the CHECKs
/// refusing an unknown kind, an unknown category, an unknown anchor rule or a
/// non-positive period.
pub async fn put_retention_policy(
    tx: &mut PgConnection,
    period: RetentionPeriod<'_>,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO retention_policy \
            (kind, jurisdiction, category, origin, period, anchor, source) \
         VALUES ($1, $2, $3, $4, $5::interval, $6, $7) \
         ON CONFLICT (kind, jurisdiction, category, origin) DO UPDATE \
            SET period = EXCLUDED.period, anchor = EXCLUDED.anchor, source = EXCLUDED.source",
    )
    .bind(period.kind)
    .bind(period.jurisdiction)
    .bind(period.category)
    .bind(period.origin)
    .bind(period.period)
    .bind(period.anchor)
    .bind(period.source)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// The whole retention register, ordered so a rendered page is stable.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn retention_policies(pool: &PgPool) -> Result<Vec<RetentionPolicyRow>, StorageError> {
    let rows = sqlx::query(
        "SELECT kind, jurisdiction, category, origin, period::text AS period, anchor, source \
         FROM retention_policy \
         ORDER BY jurisdiction, kind, category NULLS FIRST, origin NULLS FIRST",
    )
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(RetentionPolicyRow {
                kind: row.try_get("kind")?,
                jurisdiction: row.try_get("jurisdiction")?,
                period: row.try_get("period")?,
                anchor: row.try_get("anchor")?,
                source: row.try_get("source")?,
                category: row.try_get("category")?,
                origin: row.try_get("origin")?,
            })
        })
        .collect()
}

/// Replace the mirror of the audit category register (`category_map`) with
/// `rows`, `(key kind, case-folded key, category)`, in one transaction.
///
/// # Errors
/// As [`replace_category_map_on`].
pub async fn replace_category_map(
    pool: &PgPool,
    rows: &[(&str, String, String)],
) -> Result<(), StorageError> {
    let mut conn = acquire(pool).await?;
    let mut tx = conn.begin().await?;
    replace_category_map_on(&mut tx, rows).await?;
    // NOTE: our own design (#5762), the boot-time mirror of the category register.
    tx.commit().await?;
    Ok(())
}

/// Replace the mirror of the audit category register (`category_map`) with
/// `rows` on `conn`, inside the caller's transaction.
///
/// The table lock serializes replicas writing at once, so the mirror is always
/// one map whole. No openEHR spec governs the map — our own design/extension.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, including the CHECKs
/// refusing a key kind, an unfolded key or a category spelling the register
/// does not know.
pub async fn replace_category_map_on(
    conn: &mut PgConnection,
    rows: &[(&str, String, String)],
) -> Result<(), StorageError> {
    sqlx::query("LOCK TABLE category_map IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM category_map")
        .execute(&mut *conn)
        .await?;
    let kinds: Vec<&str> = rows.iter().map(|(kind, _, _)| *kind).collect();
    let keys: Vec<&str> = rows.iter().map(|(_, key, _)| key.as_str()).collect();
    let categories: Vec<&str> = rows.iter().map(|(_, _, c)| c.as_str()).collect();
    sqlx::query(
        "INSERT INTO category_map (key_kind, key, category) \
         SELECT * FROM UNNEST($1::text[], $2::text[], $3::text[])",
    )
    .bind(kinds)
    .bind(keys)
    .bind(categories)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Record one EHR's jurisdiction, anchor instant and any EHR-wide hold.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, including the CHECK refusing
/// a hold instant without a ground.
pub async fn put_retention_anchor(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    jurisdiction: &str,
    anchored_at: Option<&str>,
    hold: Option<(&str, &str)>,
) -> Result<(), StorageError> {
    let (hold_at, hold_ground) = match hold {
        Some((at, ground)) => (Some(at), Some(ground)),
        None => (None, None),
    };
    sqlx::query(
        "INSERT INTO retention_anchor (ehr_id, jurisdiction, anchored_at, hold_at, hold_ground) \
         VALUES ($1, $2, $3::timestamptz, $4::timestamptz, $5) \
         ON CONFLICT (ehr_id) DO UPDATE \
            SET jurisdiction = EXCLUDED.jurisdiction, \
                anchored_at = EXCLUDED.anchored_at, \
                hold_at = EXCLUDED.hold_at, \
                hold_ground = EXCLUDED.hold_ground",
    )
    .bind(ehr_id)
    .bind(jurisdiction)
    .bind(anchored_at)
    .bind(hold_at)
    .bind(hold_ground)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// The retention facts of one EHR, or `None` while none is recorded.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn retention_anchor(
    pool: &PgPool,
    ehr_id: EhrId,
) -> Result<Option<RetentionAnchorRow>, StorageError> {
    let row = sqlx::query(
        "SELECT jurisdiction, anchored_at, hold_at, hold_ground FROM retention_anchor \
         WHERE ehr_id = $1",
    )
    .bind(ehr_id)
    .fetch_optional(&mut *acquire(pool).await?)
    .await?;
    row.as_ref()
        .map(|row| {
            Ok(RetentionAnchorRow {
                jurisdiction: row.try_get("jurisdiction")?,
                anchored_at: row
                    .try_get::<Option<jiff_sqlx::Timestamp>, _>("anchored_at")?
                    .map(jiff_sqlx::Timestamp::to_jiff),
                hold_at: row
                    .try_get::<Option<jiff_sqlx::Timestamp>, _>("hold_at")?
                    .map(jiff_sqlx::Timestamp::to_jiff),
                hold_ground: row.try_get("hold_ground")?,
            })
        })
        .transpose()
}

/// The versioned objects of one EHR held from disposal, newest hold first.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn retention_holds(
    pool: &PgPool,
    ehr_id: EhrId,
) -> Result<Vec<RetentionHoldRow>, StorageError> {
    let rows = sqlx::query(
        "SELECT vo_id, retention_hold_at FROM vo_head \
         WHERE ehr_id = $1 AND retention_hold_at IS NOT NULL \
         ORDER BY retention_hold_at DESC, vo_id",
    )
    .bind(ehr_id)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(RetentionHoldRow {
                vo_id: row.try_get("vo_id")?,
                held_at: row
                    .try_get::<jiff_sqlx::Timestamp, _>("retention_hold_at")?
                    .to_jiff(),
            })
        })
        .collect()
}

/// Place or release the per-object retention hold that exempts one versioned
/// object from disposal (EPDV Art. 10 Abs. 2 lit. b,
/// `docs/law/ch/epdv/text-de.html`).
///
/// Returns `None` when the object does not exist, else the EHR it belongs to,
/// which the access log names.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn set_retention_hold(
    tx: &mut PgConnection,
    vo_id: VoId,
    held: bool,
) -> Result<Option<Option<EhrId>>, StorageError> {
    let row = sqlx::query(
        "UPDATE vo_head SET retention_hold_at = CASE WHEN $2 \
             THEN coalesce(retention_hold_at, now()) ELSE NULL END \
         WHERE vo_id = $1 RETURNING ehr_id",
    )
    .bind(vo_id)
    .bind(held)
    .fetch_optional(&mut *tx)
    .await?;
    row.map(|row| {
        row.try_get::<Option<Uuid>, _>("ehr_id")
            .map(|ehr| ehr.map(EhrId))
    })
    .transpose()
    .map_err(StorageError::from)
}

/// Puts the retention hold of the object `from`, when it has one, on `to` as well, with its
/// time: a copy of what is held is held.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn carry_retention_hold(
    tx: &mut PgConnection,
    from: VoId,
    to: VoId,
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE vo_head c SET retention_hold_at = h.retention_hold_at FROM vo_head h \
          WHERE c.vo_id = $2 AND h.vo_id = $1 AND h.retention_hold_at IS NOT NULL",
    )
    .bind(from)
    .bind(to)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// What has fallen due, oldest first, bounded by `limit`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn retention_due(
    pool: &PgPool,
    limit: i64,
) -> Result<Vec<RetentionDueRow>, StorageError> {
    let rows = sqlx::query(
        "SELECT ehr_id, jurisdiction, kind, category, origin, source, due_at, objects_due, \
         objects_held \
         FROM retention_due \
         ORDER BY due_at, ehr_id, kind, category NULLS FIRST, origin NULLS FIRST LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(RetentionDueRow {
                ehr_id: row.try_get("ehr_id")?,
                jurisdiction: row.try_get("jurisdiction")?,
                kind: row.try_get("kind")?,
                source: row.try_get("source")?,
                due_at: row.try_get::<jiff_sqlx::Timestamp, _>("due_at")?.to_jiff(),
                objects_due: row.try_get("objects_due")?,
                objects_held: row.try_get("objects_held")?,
                category: row.try_get("category")?,
                origin: row.try_get("origin")?,
            })
        })
        .collect()
}
