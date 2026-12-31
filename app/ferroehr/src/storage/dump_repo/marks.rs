// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The marks that stand beside the versions of an EHR and bind who may process it: read
//! for a dump, written by a load under their own ids and times (#8828).
//!
//! GDPR Art. 18 and Art. 21, and Regulation (EU) 2025/327 Art. 3(3), are the ground. No
//! openEHR spec governs a mark or an archive: our own design/extension.

use std::collections::{BTreeMap, BTreeSet};

use jiff_sqlx::Timestamp;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::ids::{EhrId, VoId};
use crate::storage::error::StorageError;
use crate::storage::{access_delay, marks};

/// Every mark of one EHR, those that were lifted or released too.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct MarkRows {
    /// The register of restrictions of processing.
    pub restrictions: Vec<Restriction>,
    /// The register of the holds that keep a result from the person.
    pub withheld: Vec<PersonHold>,
    /// The objection to research, if one was made.
    #[serde(deserialize_with = "Option::deserialize")]
    pub objection: Option<Objection>,
    /// What the retention period of the EHR runs from, and its hold from disposal.
    #[serde(deserialize_with = "Option::deserialize")]
    pub retention: Option<Retention>,
    /// The objects each held from disposal.
    pub kept: Vec<Kept>,
}

/// One restriction of processing (GDPR Art. 18).
#[derive(Debug, Serialize, Deserialize)]
pub struct Restriction {
    /// The register row id.
    pub id: Uuid,
    /// The restricted object, or `None` for the whole EHR.
    #[serde(deserialize_with = "Option::deserialize")]
    pub vo_id: Option<VoId>,
    /// The Art. 18(1) point, or `national`.
    pub ground: String,
    /// When it was requested.
    pub requested_at: jiff::Timestamp,
    /// When it was lifted, or `None` while it is in force.
    #[serde(deserialize_with = "Option::deserialize")]
    pub lifted_at: Option<jiff::Timestamp>,
    /// The controller's note.
    #[serde(deserialize_with = "Option::deserialize")]
    pub note: Option<String>,
}

/// One hold on a result (Regulation (EU) 2025/327 Art. 3(3)).
#[derive(Debug, Serialize, Deserialize)]
pub struct PersonHold {
    /// The register row id.
    pub id: Uuid,
    /// The held object.
    pub vo_id: VoId,
    /// `category` or `professional`.
    pub basis: String,
    /// When it began.
    pub withheld_at: jiff::Timestamp,
    /// When it ends by itself.
    pub withheld_until: jiff::Timestamp,
    /// When a professional released it.
    #[serde(deserialize_with = "Option::deserialize")]
    pub released_at: Option<jiff::Timestamp>,
    /// When the access log said that it ended by itself.
    #[serde(deserialize_with = "Option::deserialize")]
    pub expiry_recorded_at: Option<jiff::Timestamp>,
    /// The professional's reason.
    #[serde(deserialize_with = "Option::deserialize")]
    pub note: Option<String>,
}

impl PersonHold {
    /// Whether it keeps the object from the person at `now`.
    fn in_force(&self, now: jiff::Timestamp) -> bool {
        self.released_at.is_none() && self.withheld_until > now
    }
}

/// The objection to research (GDPR Art. 21(6)).
#[derive(Debug, Serialize, Deserialize)]
pub struct Objection {
    /// When the subject objected.
    pub objected_at: jiff::Timestamp,
    /// The ground that overrides it, or `None` while it stands.
    #[serde(deserialize_with = "Option::deserialize")]
    pub overridden: Option<String>,
}

/// What the retention period of one EHR runs from.
#[derive(Debug, Serialize, Deserialize)]
pub struct Retention {
    /// The ISO 3166-1 alpha-2 jurisdiction whose periods apply.
    pub jurisdiction: String,
    /// The anchor event, once known.
    #[serde(deserialize_with = "Option::deserialize")]
    pub anchored_at: Option<jiff::Timestamp>,
    /// When the whole EHR was held from disposal.
    #[serde(deserialize_with = "Option::deserialize")]
    pub hold_at: Option<jiff::Timestamp>,
    /// The ground of that hold.
    #[serde(deserialize_with = "Option::deserialize")]
    pub hold_ground: Option<String>,
}

/// One object held from disposal.
#[derive(Debug, Serialize, Deserialize)]
pub struct Kept {
    /// The held object.
    pub vo_id: VoId,
    /// When the hold was placed.
    pub held_at: jiff::Timestamp,
}

/// The marks an object has in force, as `vo_head` states them.
#[derive(Debug, Default, PartialEq, Eq)]
struct OfObject {
    restricted_at: Option<jiff::Timestamp>,
    withheld_until: Option<jiff::Timestamp>,
    kept_at: Option<jiff::Timestamp>,
}

impl MarkRows {
    /// Whether the whole EHR is under a restriction of processing.
    #[must_use]
    pub fn restricts_the_ehr(&self) -> bool {
        self.restricted_since(None).is_some()
    }

    /// Whether an objection to research stands.
    #[must_use]
    pub fn objects(&self) -> bool {
        self.objection
            .as_ref()
            .is_some_and(|objection| objection.overridden.is_none())
    }

    /// Whether a restriction is in force, on the EHR or on an object of it.
    #[must_use]
    pub fn restricts(&self) -> bool {
        self.restrictions.iter().any(|row| row.lifted_at.is_none())
    }

    /// Whether a result is kept from the person at `now`.
    #[must_use]
    pub fn withholds(&self, now: jiff::Timestamp) -> bool {
        self.withheld.iter().any(|row| row.in_force(now))
    }

    /// Since when a restriction in force reaches `object`, or the whole EHR for `None`.
    fn restricted_since(&self, object: Option<VoId>) -> Option<jiff::Timestamp> {
        self.restrictions
            .iter()
            .filter(|row| row.lifted_at.is_none())
            .filter(|row| row.vo_id.is_none() || row.vo_id == object)
            .map(|row| row.requested_at)
            .min()
    }

    /// What `object` has to state while these marks are in force.
    fn of_object(&self, object: VoId) -> OfObject {
        OfObject {
            restricted_at: self.restricted_since(Some(object)),
            withheld_until: self
                .withheld
                .iter()
                .filter(|row| row.vo_id == object && row.released_at.is_none())
                .map(|row| row.withheld_until)
                .max(),
            kept_at: self
                .kept
                .iter()
                .find(|row| row.vo_id == object)
                .map(|row| row.held_at),
        }
    }

    /// The marks in force here at `now` that `stored` neither has in force nor knows as lifted
    /// or released, each in words with the object it is on.
    #[must_use]
    pub fn lacking_in(&self, stored: &Self, now: jiff::Timestamp) -> BTreeSet<String> {
        let mut lacking = BTreeSet::new();
        for row in self
            .restrictions
            .iter()
            .filter(|row| row.lifted_at.is_none())
        {
            let known = stored.restrictions.iter().any(|other| other.id == row.id);
            if !known && stored.restricted_since(row.vo_id).is_none() {
                let on = row
                    .vo_id
                    .map_or_else(|| "the EHR".to_owned(), |object| object.to_string());
                lacking.insert(format!("a restriction of processing on {on}"));
            }
        }
        for row in self.withheld.iter().filter(|row| row.in_force(now)) {
            let covered = stored.withheld.iter().any(|other| {
                other.id == row.id || (other.vo_id == row.vo_id && other.in_force(now))
            });
            if !covered {
                lacking.insert(format!("a hold that keeps {} from the person", row.vo_id));
            }
        }
        if self.objects() && stored.objection.is_none() {
            lacking.insert("an objection to research".to_owned());
        }
        let held = |rows: &Self| {
            rows.retention
                .as_ref()
                .is_some_and(|row| row.hold_at.is_some())
        };
        if held(self) && !held(stored) {
            lacking.insert("a hold of the EHR from disposal".to_owned());
        }
        for row in &self.kept {
            if !stored.kept.iter().any(|other| other.vo_id == row.vo_id) {
                lacking.insert(format!("a hold of {} from disposal", row.vo_id));
            }
        }
        lacking
    }

    /// The objects the marks name.
    fn named(&self) -> impl Iterator<Item = VoId> + '_ {
        let restricted = self.restrictions.iter().filter_map(|row| row.vo_id);
        restricted
            .chain(self.withheld.iter().map(|row| row.vo_id))
            .chain(self.kept.iter().map(|row| row.vo_id))
    }
}

/// The instant a nullable column holds.
fn instant(
    row: &sqlx::postgres::PgRow,
    column: &str,
) -> Result<Option<jiff::Timestamp>, StorageError> {
    Ok(row
        .try_get::<Option<Timestamp>, _>(column)?
        .map(Timestamp::to_jiff))
}

/// The instant a column that is never `NULL` holds.
fn stated(row: &sqlx::postgres::PgRow, column: &str) -> Result<jiff::Timestamp, StorageError> {
    Ok(row.try_get::<Timestamp, _>(column)?.to_jiff())
}

/// Every mark of `ehr_id`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn read(conn: &mut PgConnection, ehr_id: EhrId) -> Result<MarkRows, StorageError> {
    let restrictions = sqlx::query(
        "SELECT id, vo_id, ground, requested_at, lifted_at, note FROM restriction \
         WHERE ehr_id = $1 ORDER BY requested_at, id",
    )
    .bind(ehr_id)
    .fetch_all(&mut *conn)
    .await?;
    let withheld = sqlx::query(
        "SELECT id, vo_id, basis, withheld_at, withheld_until, released_at, expiry_recorded_at, \
                note FROM access_delay WHERE ehr_id = $1 ORDER BY withheld_at, id",
    )
    .bind(ehr_id)
    .fetch_all(&mut *conn)
    .await?;
    let of_ehr = sqlx::query(
        "SELECT e.research_objected_at, e.research_objection_ground, a.jurisdiction, \
                a.anchored_at, a.hold_at, a.hold_ground \
         FROM ehr e LEFT JOIN retention_anchor a ON a.ehr_id = e.id WHERE e.id = $1",
    )
    .bind(ehr_id)
    .fetch_one(&mut *conn)
    .await?;
    let kept = sqlx::query(
        "SELECT vo_id, retention_hold_at FROM vo_head \
         WHERE ehr_id = $1 AND retention_hold_at IS NOT NULL ORDER BY vo_id",
    )
    .bind(ehr_id)
    .fetch_all(&mut *conn)
    .await?;
    let objection = instant(&of_ehr, "research_objected_at")?
        .map(|objected_at| {
            Ok::<_, StorageError>(Objection {
                objected_at,
                overridden: of_ehr.try_get("research_objection_ground")?,
            })
        })
        .transpose()?;
    let retention = of_ehr
        .try_get::<Option<String>, _>("jurisdiction")?
        .map(|jurisdiction| {
            Ok::<_, StorageError>(Retention {
                jurisdiction,
                anchored_at: instant(&of_ehr, "anchored_at")?,
                hold_at: instant(&of_ehr, "hold_at")?,
                hold_ground: of_ehr.try_get("hold_ground")?,
            })
        })
        .transpose()?;
    Ok(MarkRows {
        restrictions: restrictions
            .iter()
            .map(|row| {
                Ok(Restriction {
                    id: row.try_get("id")?,
                    vo_id: row.try_get("vo_id")?,
                    ground: row.try_get("ground")?,
                    requested_at: stated(row, "requested_at")?,
                    lifted_at: instant(row, "lifted_at")?,
                    note: row.try_get("note")?,
                })
            })
            .collect::<Result<_, StorageError>>()?,
        withheld: withheld
            .iter()
            .map(|row| {
                Ok(PersonHold {
                    id: row.try_get("id")?,
                    vo_id: row.try_get("vo_id")?,
                    basis: row.try_get("basis")?,
                    withheld_at: stated(row, "withheld_at")?,
                    withheld_until: stated(row, "withheld_until")?,
                    released_at: instant(row, "released_at")?,
                    expiry_recorded_at: instant(row, "expiry_recorded_at")?,
                    note: row.try_get("note")?,
                })
            })
            .collect::<Result<_, StorageError>>()?,
        objection,
        retention,
        kept: kept
            .iter()
            .map(|row| {
                Ok(Kept {
                    vo_id: row.try_get("vo_id")?,
                    held_at: stated(row, "retention_hold_at")?,
                })
            })
            .collect::<Result<_, StorageError>>()?,
    })
}

/// Writes the marks of `ehr_id`, whose versions `tx` has written, and computes from them
/// what the read paths ask.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, a row the registers refuse included.
pub async fn write(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    rows: &MarkRows,
) -> Result<(), StorageError> {
    write_restrictions(tx, ehr_id, &rows.restrictions).await?;
    write_withheld(tx, ehr_id, &rows.withheld).await?;
    if let Some(objection) = &rows.objection {
        sqlx::query(
            "UPDATE ehr SET research_objected_at = $2, research_objection_ground = $3 \
             WHERE id = $1",
        )
        .bind(ehr_id)
        .bind(Timestamp::from(objection.objected_at))
        .bind(&objection.overridden)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(retention) = &rows.retention {
        sqlx::query(
            "INSERT INTO retention_anchor \
                 (ehr_id, jurisdiction, anchored_at, hold_at, hold_ground) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(ehr_id)
        .bind(&retention.jurisdiction)
        .bind(retention.anchored_at.map(Timestamp::from))
        .bind(retention.hold_at.map(Timestamp::from))
        .bind(&retention.hold_ground)
        .execute(&mut *tx)
        .await?;
    }
    let objects: Vec<Uuid> = rows.kept.iter().map(|row| row.vo_id.0).collect();
    let since: Vec<Timestamp> = rows
        .kept
        .iter()
        .map(|row| Timestamp::from(row.held_at))
        .collect();
    sqlx::query(
        "UPDATE vo_head h SET retention_hold_at = t.held_at \
         FROM unnest($2::uuid[], $3::timestamptz[]) AS t (vo_id, held_at) \
         WHERE h.vo_id = t.vo_id AND h.ehr_id = $1",
    )
    .bind(ehr_id)
    .bind(objects)
    .bind(since)
    .execute(&mut *tx)
    .await?;
    marks::refresh_restriction_marks(tx, ehr_id).await?;
    let held: Vec<VoId> = rows.withheld.iter().map(|row| row.vo_id).collect();
    access_delay::refresh_marks(tx, &held).await
}

/// Writes the register rows `rows` of `ehr_id`.
async fn write_restrictions(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    rows: &[Restriction],
) -> Result<(), StorageError> {
    let requested: Vec<Timestamp> = rows
        .iter()
        .map(|row| Timestamp::from(row.requested_at))
        .collect();
    let lifted: Vec<Option<Timestamp>> = rows
        .iter()
        .map(|row| row.lifted_at.map(Timestamp::from))
        .collect();
    sqlx::query(
        "INSERT INTO restriction (ehr_id, id, vo_id, ground, note, requested_at, lifted_at) \
         SELECT $1, t.* FROM unnest($2::uuid[], $3::uuid[], $4::text[], $5::text[], \
                                    $6::timestamptz[], $7::timestamptz[]) AS t",
    )
    .bind(ehr_id)
    .bind(rows.iter().map(|row| row.id).collect::<Vec<_>>())
    .bind(
        rows.iter()
            .map(|row| row.vo_id.map(|object| object.0))
            .collect::<Vec<_>>(),
    )
    .bind(
        rows.iter()
            .map(|row| row.ground.as_str())
            .collect::<Vec<_>>(),
    )
    .bind(
        rows.iter()
            .map(|row| row.note.as_deref())
            .collect::<Vec<_>>(),
    )
    .bind(requested)
    .bind(lifted)
    .execute(tx)
    .await?;
    Ok(())
}

/// Writes the register rows `rows` of `ehr_id`.
async fn write_withheld(
    tx: &mut PgConnection,
    ehr_id: EhrId,
    rows: &[PersonHold],
) -> Result<(), StorageError> {
    let begun: Vec<Timestamp> = rows
        .iter()
        .map(|row| Timestamp::from(row.withheld_at))
        .collect();
    let ends: Vec<Timestamp> = rows
        .iter()
        .map(|row| Timestamp::from(row.withheld_until))
        .collect();
    let released: Vec<Option<Timestamp>> = rows
        .iter()
        .map(|row| row.released_at.map(Timestamp::from))
        .collect();
    let expired: Vec<Option<Timestamp>> = rows
        .iter()
        .map(|row| row.expiry_recorded_at.map(Timestamp::from))
        .collect();
    sqlx::query(
        "INSERT INTO access_delay (ehr_id, id, vo_id, basis, note, withheld_at, withheld_until, \
                                   released_at, expiry_recorded_at) \
         SELECT $1, t.* FROM unnest($2::uuid[], $3::uuid[], $4::text[], $5::text[], \
                                    $6::timestamptz[], $7::timestamptz[], $8::timestamptz[], \
                                    $9::timestamptz[]) AS t",
    )
    .bind(ehr_id)
    .bind(rows.iter().map(|row| row.id).collect::<Vec<_>>())
    .bind(rows.iter().map(|row| row.vo_id.0).collect::<Vec<_>>())
    .bind(
        rows.iter()
            .map(|row| row.basis.as_str())
            .collect::<Vec<_>>(),
    )
    .bind(
        rows.iter()
            .map(|row| row.note.as_deref())
            .collect::<Vec<_>>(),
    )
    .bind(begun)
    .bind(ends)
    .bind(released)
    .bind(expired)
    .execute(tx)
    .await?;
    Ok(())
}

/// Which mark of `rows` the store does not state for `ehr_id`, or `None` when it states each
/// one: read from what the refusals ask, so a mark that would bind nobody is found before
/// the record is stored.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn not_in_force(
    conn: &mut PgConnection,
    ehr_id: EhrId,
    rows: &MarkRows,
) -> Result<Option<String>, StorageError> {
    let ehr = sqlx::query("SELECT restricted_at, hidden_at FROM ehr WHERE id = $1")
        .bind(ehr_id)
        .fetch_one(&mut *conn)
        .await?;
    if instant(&ehr, "restricted_at")? != rows.restricted_since(None) {
        return Ok(Some("the restriction of the EHR".to_owned()));
    }
    let hides = rows.restricts_the_ehr() || rows.objects();
    if instant(&ehr, "hidden_at")?.is_some() != hides {
        return Ok(Some("what hides the EHR".to_owned()));
    }
    let heads = sqlx::query(
        "SELECT vo_id, restricted_at, person_withheld_until, retention_hold_at FROM vo_head \
         WHERE ehr_id = $1",
    )
    .bind(ehr_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut stated = BTreeMap::new();
    for row in &heads {
        let of_object = OfObject {
            restricted_at: instant(row, "restricted_at")?,
            withheld_until: instant(row, "person_withheld_until")?,
            kept_at: instant(row, "retention_hold_at")?,
        };
        stated.insert(row.try_get::<Uuid, _>("vo_id")?, of_object);
    }
    if let Some(object) = rows.named().find(|object| !stated.contains_key(&object.0)) {
        return Ok(Some(format!(
            "a mark on {object}, which the record does not hold,"
        )));
    }
    Ok(stated
        .iter()
        .find(|(object, of_object)| **of_object != rows.of_object(VoId(**object)))
        .map(|(object, _)| format!("the marks on {object}")))
}

/// How many erased EHRs a replay after a restore held for a person and are still here, also
/// once their act is closed.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn erased_and_here(pool: &PgPool) -> Result<u64, StorageError> {
    let here: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM withdrawal w JOIN ehr e ON e.id = w.object_id WHERE w.held",
    )
    .fetch_one(&mut *acquire(pool).await?)
    .await?;
    Ok(here.unsigned_abs())
}
