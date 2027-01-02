// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The register and mark of the EHDS Art. 3(3) delay of the person's own
//! access.
//!
//! Regulation (EU) 2025/327 Art. 3(3) lets a Member State delay a person's
//! access to their data "for a limited period of time until a health
//! professional is able to properly communicate and explain" it
//! (`docs/law/eu/ehds/text.html`). `access_delay` holds each hold on one
//! versioned object, and `vo_head.person_withheld_until` is the mark the
//! patient-context read paths filter on: the latest end of the holds not
//! released. Every comparison with the clock runs in the database, so the
//! mark and the reads agree on one `now()`. No openEHR spec governs a delay of
//! the person's access: our own design/extension.

use std::collections::BTreeMap;

use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
/// One row of the access-delay register, serialized as the admin register
/// route answers it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AccessDelayRow {
    /// The register row id.
    pub id: Uuid,
    /// The EHR the held object belongs to.
    pub ehr_id: EhrId,
    /// The held versioned object.
    pub vo_id: VoId,
    /// `category` when the deployment's configured category held the object at
    /// its creation, `professional` when a health professional placed the hold.
    pub basis: String,
    /// When the hold began.
    pub withheld_at: jiff::Timestamp,
    /// When the hold ends by itself.
    pub withheld_until: jiff::Timestamp,
    /// When a professional released it, or `None`.
    pub released_at: Option<jiff::Timestamp>,
    /// The professional's free-text note.
    pub note: Option<String>,
}

/// One hold whose end passed without a release.
#[derive(Debug, Clone, Copy)]
pub struct ExpiredHold {
    /// The EHR the object belongs to.
    pub ehr_id: EhrId,
    /// The object the hold no longer withholds.
    pub vo_id: VoId,
}

/// Hold a newly created COMPOSITION for `hours` when the category map places
/// it in one of `categories`; returns whether it was held.
///
/// The object's categories are read as the retention register reads them:
/// the template's mapping first, the root archetype's when the template has
/// none (`category_map`, the boot mirror of `[audit.categories]`).
///
/// The `hours` count from `registered`, or from now when that is absent or ahead;
/// where they have passed, nothing is held.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn hold_new_composition(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    vo_id: VoId,
    content: (Option<&str>, Option<&str>),
    categories: &[String],
    hours: i32,
    registered: Option<jiff::Timestamp>,
) -> Result<bool, StorageError> {
    let (template_id, root_archetype) = content;
    let held: Option<Uuid> = sqlx::query_scalar(
        "WITH c AS (SELECT coalesce(\
             (SELECT array_agg(m.category) FROM category_map m \
               WHERE m.key_kind = 'template' AND m.key = lower($3::text COLLATE \"C\")), \
             (SELECT array_agg(m.category) FROM category_map m \
               WHERE m.key_kind = 'archetype' AND m.key = lower($4::text COLLATE \"C\"))) AS cats), \
         held AS (INSERT INTO access_delay (ehr_id, vo_id, basis, withheld_until) \
             SELECT $1, $2, 'category', counted.ends FROM c, \
                    (SELECT least($7::timestamptz, now()) + make_interval(hours => $6) AS ends) \
                      AS counted \
              WHERE c.cats && $5::text[] AND counted.ends > now() RETURNING vo_id, withheld_until) \
         UPDATE vo_head h SET person_withheld_until = held.withheld_until FROM held \
          WHERE h.vo_id = held.vo_id RETURNING h.vo_id",
    )
    .bind(ehr_id)
    .bind(vo_id)
    .bind(template_id)
    .bind(root_archetype)
    .bind(categories)
    .bind(hours)
    .bind(registered.map(jiff_sqlx::Timestamp::from))
    .fetch_optional(&mut *tx)
    .await?;
    Ok(held.is_some())
}

/// The end of the delay of the latest version of the COMPOSITION `$2` of the EHR `$1`, `$4` hours
/// after its first hold, and whether a professional has released one since (`explained`).
// NOTE: EHDS Art. 3(3), a delay is "for a limited period of time", so a repeated hold
// counts from the first; a new version is new data to explain. Our own design.
macro_rules! own_limit {
    () => {
        "(SELECT coalesce(min(greatest(d.withheld_at, v.committed_at)), now()) \
                 + make_interval(hours => $4) AS ends, \
                 bool_or(d.released_at IS NOT NULL) AS explained \
            FROM vo_head h \
            JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
             AND v.sys_version = h.trunk_head_sys_version \
            LEFT JOIN access_delay d ON d.ehr_id = $1 AND d.vo_id = h.vo_id \
             AND coalesce(d.released_at, d.withheld_until) > v.committed_at \
           WHERE h.vo_id = $2 AND h.kind = 'COMPOSITION' \
           GROUP BY h.vo_id)"
    };
}

/// Hold one COMPOSITION on a professional's act and refresh its mark.
///
/// Every hold of the latest version ends within `hours` of the first one: a hold that
/// was in force when the version was committed, or was placed since. The hold ends at
/// `until`, or at that limit when no end is given. `None` when nothing was held: the
/// object is no COMPOSITION, the limit has passed, or `until` is not after now and
/// within it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn hold(
    tx: &mut PgConnection,
    target: (EhrId, VoId),
    until: Option<jiff::Timestamp>,
    hours: i32,
    note: Option<&str>,
) -> Result<Option<Uuid>, StorageError> {
    let (ehr_id, vo_id) = target;
    let id: Option<Uuid> = sqlx::query_scalar(concat!(
        "INSERT INTO access_delay (ehr_id, vo_id, basis, withheld_until, note) \
         SELECT $1, $2, 'professional', coalesce($3::timestamptz, longest.ends), $5 \
           FROM ",
        own_limit!(),
        " longest \
          WHERE longest.ends > now() \
            AND ($3::timestamptz IS NULL OR ($3::timestamptz > now() \
                 AND $3::timestamptz <= longest.ends)) \
         RETURNING id"
    ))
    .bind(ehr_id)
    .bind(vo_id)
    .bind(until.map(jiff_sqlx::Timestamp::from))
    .bind(hours)
    .bind(note)
    .fetch_optional(&mut *tx)
    .await?;
    if id.is_some() {
        refresh_marks(tx, &[vo_id]).await?;
    }
    Ok(id)
}

/// What the register says of a hold that came with a move.
macro_rules! came_along {
    () => {
        "'placed with the hold on the document this one was moved from'"
    };
}

/// Holds the copy from its patient for as long as a professional holds `from` back.
///
/// For a document that comes back, `original` is what it was in this record before, and decides:
/// its hold, of whatever basis, goes on until the same end. Of `from` a hold counts then only
/// when a professional placed it there, not when it had come along. The later end applies.
///
/// The hold ends no later than the copy's own limit, `hours` after the first hold of its latest
/// version; `None` where the register is off and states no limit. It answers until when, and
/// `None` when nothing is placed: neither is held, the copy is held that long already, its
/// limit has passed, or a professional has released its latest version since.
///
/// The register says why, and nothing of what was said about `from`: that is about another
/// patient. No openEHR spec governs it: our own design (#8907).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn hold_alike(
    tx: &mut PgConnection,
    (from, original): (VoId, Option<VoId>),
    (ehr_id, copy): (EhrId, VoId),
    hours: Option<i32>,
) -> Result<Option<jiff_sqlx::Timestamp>, StorageError> {
    let until = sqlx::query_scalar(concat!(
        "INSERT INTO access_delay (ehr_id, vo_id, basis, withheld_until, note) \
         SELECT $1, $2, d.basis, least(d.withheld_until, own.ends), ",
        came_along!(),
        " FROM access_delay d CROSS JOIN ",
        own_limit!(),
        " own \
          WHERE (d.vo_id = $5 OR (d.vo_id = $3 AND d.basis = 'professional' \
                AND ($5::uuid IS NULL OR d.note IS DISTINCT FROM ",
        came_along!(),
        "))) \
            AND d.released_at IS NULL \
            AND least(d.withheld_until, own.ends) > now() \
            AND own.explained IS NOT TRUE \
            AND NOT EXISTS (SELECT FROM access_delay o \
                  WHERE o.vo_id = $2 AND o.basis = 'professional' AND o.released_at IS NULL \
                    AND o.withheld_until >= least(d.withheld_until, own.ends)) \
          ORDER BY d.withheld_until DESC LIMIT 1 \
         RETURNING withheld_until"
    ))
    .bind(ehr_id)
    .bind(copy)
    .bind(from)
    .bind(hours)
    .bind(original)
    .fetch_optional(&mut *tx)
    .await?;
    if until.is_some() {
        refresh_marks(tx, &[copy]).await?;
    }
    Ok(until)
}

/// Holds the COMPOSITION `vo_id` until `until`, when a professional holds it where the import
/// of the CONTRIBUTION `contribution_id` came from, and answers whether it did.
///
/// The hold ends no later than `hours` after the first hold of its latest version, which is
/// the import. Nothing is held when that version came otherwise, when a professional ever
/// released the object here, when one holds it that long already, or when the end has passed.
/// No openEHR spec governs it: our own design (#8837).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn hold_as_told(
    tx: &mut PgConnection,
    (ehr_id, vo_id): (EhrId, VoId),
    contribution_id: Uuid,
    until: jiff::Timestamp,
    hours: i32,
) -> Result<bool, StorageError> {
    let held = sqlx::query(concat!(
        "INSERT INTO access_delay (ehr_id, vo_id, basis, withheld_until, note) \
         SELECT $1, $2, 'professional', least($3::timestamptz, own.ends), \
                'placed with the hold an EHR Extract told of' \
           FROM ",
        own_limit!(),
        " own \
           JOIN vo_head l ON l.vo_id = $2 \
           JOIN version b ON b.tier = l.tier AND b.vo_id = l.vo_id \
            AND b.sys_version = l.trunk_head_sys_version \
          WHERE b.contribution_id = $5 \
            AND least($3::timestamptz, own.ends) > now() \
            AND NOT EXISTS (SELECT FROM access_delay o \
                  WHERE o.vo_id = $2 AND (o.released_at IS NOT NULL \
                     OR (o.basis = 'professional' \
                         AND o.withheld_until >= least($3::timestamptz, own.ends))))"
    ))
    .bind(ehr_id)
    .bind(vo_id)
    .bind(jiff_sqlx::Timestamp::from(until))
    .bind(hours)
    .bind(contribution_id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if held {
        refresh_marks(tx, &[vo_id]).await?;
    }
    Ok(held)
}

/// Writes `row`, a hold a professional placed, into the register under its own id, or its
/// release when the register holds it, and refreshes the mark: how a restored store gets
/// back a hold it lost (#8361).
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn put(tx: &mut PgConnection, row: &AccessDelayRow) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO access_delay (id, ehr_id, vo_id, basis, withheld_at, withheld_until, \
                                   released_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) \
         ON CONFLICT (id) DO UPDATE SET released_at = excluded.released_at",
    )
    .bind(row.id)
    .bind(row.ehr_id)
    .bind(row.vo_id)
    .bind(&row.basis)
    .bind(jiff_sqlx::Timestamp::from(row.withheld_at))
    .bind(jiff_sqlx::Timestamp::from(row.withheld_until))
    .bind(row.released_at.map(jiff_sqlx::Timestamp::from))
    .execute(&mut *tx)
    .await?;
    refresh_marks(tx, &[row.vo_id]).await
}

/// Release every hold of one object still in force and refresh its mark;
/// returns how many holds were released.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn release(tx: &mut PgConnection, vo_id: VoId) -> Result<u64, StorageError> {
    let released = sqlx::query(
        "UPDATE access_delay SET released_at = now() \
         WHERE vo_id = $1 AND released_at IS NULL AND withheld_until > now()",
    )
    .bind(vo_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    refresh_marks(tx, &[vo_id]).await?;
    Ok(released)
}

/// Recompute the mark of each of `objects`: the latest end of its holds not
/// released, or `NULL`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(in crate::storage) async fn refresh_marks(
    tx: &mut PgConnection,
    objects: &[VoId],
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE vo_head h SET person_withheld_until = (\
             SELECT max(d.withheld_until) FROM access_delay d \
              WHERE d.vo_id = h.vo_id AND d.released_at IS NULL) \
         WHERE h.vo_id = ANY($1)",
    )
    .bind(objects.iter().map(|object| object.0).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Whether the object is withheld from the person now; `false` for an
/// unknown object.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn is_withheld(conn: &mut PgConnection, vo_id: VoId) -> Result<bool, StorageError> {
    let withheld: Option<bool> = sqlx::query_scalar(
        "SELECT coalesce(person_withheld_until > now(), false) FROM vo_head WHERE vo_id = $1",
    )
    .bind(vo_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(withheld.unwrap_or(false))
}

/// Until when each of `objects` is held from the person on one of the `bases` of a hold; one
/// that is not held so now is not among them.
///
/// # Errors
/// [`StorageError`] when no connection is free or the read fails.
pub async fn held_until(
    pool: &PgPool,
    objects: &[Uuid],
    bases: &[&str],
) -> Result<BTreeMap<Uuid, jiff::Timestamp>, StorageError> {
    let holds: Vec<(Uuid, jiff_sqlx::Timestamp)> = sqlx::query_as(
        "SELECT vo_id, max(withheld_until) FROM access_delay \
          WHERE vo_id = ANY ($1) AND basis = ANY ($2) AND released_at IS NULL AND withheld_until > now() \
          GROUP BY vo_id",
    )
    .bind(objects)
    .bind(bases)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    Ok(holds
        .into_iter()
        .map(|(vo_id, until)| (vo_id, until.to_jiff()))
        .collect())
}

/// The register rows of one EHR, newest hold first.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn register(pool: &PgPool, ehr_id: EhrId) -> Result<Vec<AccessDelayRow>, StorageError> {
    let rows = sqlx::query(
        "SELECT id, ehr_id, vo_id, basis, withheld_at, withheld_until, released_at, note \
         FROM access_delay WHERE ehr_id = $1 ORDER BY withheld_at DESC, id DESC",
    )
    .bind(ehr_id)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter().map(row_of).collect()
}

/// Every hold of the EHRs `ehr_ids`, oldest hold first.
///
/// A replay of them in order ends in the state each object is in now. Each is
/// answered, while it is in force at `now`, with the CONTRIBUTIONs that committed or attested a
/// version of its object and of no object the person may read, which are the ones a read of the
/// CONTRIBUTION answers the person as absent.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn holds_of(
    pool: &PgPool,
    ehr_ids: &[Uuid],
    now: jiff::Timestamp,
) -> Result<Vec<(AccessDelayRow, Vec<Uuid>)>, StorageError> {
    let rows = sqlx::query(
        "SELECT d.id, d.ehr_id, d.vo_id, d.basis, d.withheld_at, d.withheld_until, \
                d.released_at, d.note, \
                CASE WHEN d.released_at IS NULL AND d.withheld_until > $2 THEN ARRAY( \
                    SELECT c.id FROM ( \
                        SELECT v.contribution_id AS id FROM version v WHERE v.vo_id = d.vo_id \
                        UNION \
                        SELECT a.contribution_id FROM vo_attestation a \
                         WHERE a.vo_id = d.vo_id) c \
                     WHERE NOT EXISTS ( \
                        SELECT 1 FROM ( \
                            SELECT m.vo_id FROM version m WHERE m.contribution_id = c.id \
                            UNION ALL \
                            SELECT t.vo_id FROM vo_attestation t \
                             WHERE t.contribution_id = c.id) o \
                          JOIN vo_head h ON h.vo_id = o.vo_id \
                         WHERE (h.person_withheld_until > $2) IS NOT TRUE)) \
                ELSE '{}'::uuid[] END AS contributions \
         FROM access_delay d WHERE d.ehr_id = ANY($1) ORDER BY d.withheld_at, d.id",
    )
    .bind(ehr_ids)
    .bind(jiff_sqlx::Timestamp::from(now))
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    rows.iter()
        .map(|row| Ok((row_of(row)?, row.try_get("contributions")?)))
        .collect()
}

/// One register row as the two reads above select it.
fn row_of(row: &sqlx::postgres::PgRow) -> Result<AccessDelayRow, StorageError> {
    Ok(AccessDelayRow {
        id: row.try_get("id")?,
        ehr_id: row.try_get("ehr_id")?,
        vo_id: row.try_get("vo_id")?,
        basis: row.try_get("basis")?,
        withheld_at: row
            .try_get::<jiff_sqlx::Timestamp, _>("withheld_at")?
            .to_jiff(),
        withheld_until: row
            .try_get::<jiff_sqlx::Timestamp, _>("withheld_until")?
            .to_jiff(),
        released_at: row
            .try_get::<Option<jiff_sqlx::Timestamp>, _>("released_at")?
            .map(jiff_sqlx::Timestamp::to_jiff),
        note: row.try_get("note")?,
    })
}

/// Stamp every hold whose end passed unreleased and unrecorded, and return
/// them, so each expiry is recorded once; the caller commits once the records
/// are written.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn take_expired(tx: &mut PgConnection) -> Result<Vec<ExpiredHold>, StorageError> {
    let rows = sqlx::query(
        "UPDATE access_delay SET expiry_recorded_at = now() \
         WHERE released_at IS NULL AND expiry_recorded_at IS NULL AND withheld_until <= now() \
         RETURNING ehr_id, vo_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(ExpiredHold {
                ehr_id: row.try_get("ehr_id")?,
                vo_id: row.try_get("vo_id")?,
            })
        })
        .collect()
}
