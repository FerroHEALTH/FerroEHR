// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number the Registry states for two patients at once (#8857).
//!
//! `FerroPIX` states one so after a steward took a record out of a person and both carry
//! the number of an authoritative domain. The number stays with the patient whose
//! `PERSON` carries it and opens that record as before, so one typing error at one
//! source closes nobody's record; who may read the record is told. Each other patient has
//! a row of `party.pmir_number_claim` until the Registry states the number for one of
//! them alone. Once nobody else has it, the one who is left is read back from the
//! Registry, and that message gives it to them. PMIR 1.6.0 §2:3.93.4.1.3 leaves the
//! Consumer's handling to its capabilities: our own design.

use std::collections::BTreeSet;

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::read_back::ReadBackError;
use super::subscribe::Subscription;
use super::{FeedEvent, Identifier};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::storage::record_doubt::{Doubt, Standing};
use crate::storage::subject_ehrs::ehrs_of_subjects;

/// Whether a patient other than those merged into another one carries the number of the
/// claim `c`: their `PERSON` keeps it.
macro_rules! kept {
    () => {
        "EXISTS (SELECT FROM binding_patient_identifier b \
           LEFT JOIN pmir_identity i ON i.person_id = b.holder_id \
         WHERE b.issuer = c.issuer AND b.value = c.value AND b.lifecycle_state IN ('532', '553') \
           AND (i.pix_id IS NULL OR (i.merged_into IS NULL AND i.pix_id <> c.pix_id)))"
    };
}

/// A number of more than one patient, as an operator reads it: whose it is, and never the
/// number itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NumberOfTwo {
    /// The domain of the number.
    pub domain: String,
    /// Since when the store knows that it is stated for more than one.
    pub since: jiff::Timestamp,
    /// The Registry's `Patient.id` of the patient whose record it opens; `None` when it
    /// opens nobody's.
    pub opens_for: Option<String>,
    /// The records it opens.
    pub ehr_ids: Vec<EhrId>,
    /// The Registry's `Patient.id`s of the other patients it is stated for.
    pub also_stated_for: Vec<String>,
}

/// One number of more than one patient as the party store holds it.
#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    issuer: String,
    since: jiff_sqlx::Timestamp,
    claimants: Vec<String>,
    person: Option<Uuid>,
    holder: Option<String>,
}

/// The numbers of more than one patient, oldest first.
const NUMBERS: &str = "SELECT (array_agg(c.id ORDER BY c.id))[1] AS id, c.issuer, \
       min(c.since) AS since, array_agg(c.pix_id ORDER BY c.pix_id) AS claimants, \
       h.person_id AS person, h.pix_id AS holder \
     FROM pmir_number_claim c \
       LEFT JOIN LATERAL (SELECT i.person_id, i.pix_id FROM binding_patient_identifier b \
           JOIN pmir_identity i ON i.person_id = b.holder_id \
          WHERE b.issuer = c.issuer AND b.value = c.value AND b.lifecycle_state IN ('532', '553') \
          ORDER BY i.merged_into IS NOT NULL, i.pix_id LIMIT 1) h ON true \
     GROUP BY c.issuer, c.value, h.person_id, h.pix_id ORDER BY 3, 1";

/// A number an apply found with another patient, for the patient it is stated for.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Claim {
    /// The domain of the number.
    pub(super) issuer: String,
    /// The number.
    pub(super) value: String,
    /// The Registry's `Patient.id`.
    pub(super) pix: String,
    /// The `DV_IDENTIFIER` type of the domain.
    pub(super) identifier_type: String,
}

/// Whether a patient outside `named` with a `PERSON` waits for `identifier`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn is_claimed(
    conn: &mut PgConnection,
    identifier: &Identifier,
    named: &[String],
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pmir_number_claim c \
           JOIN pmir_identity i ON i.pix_id = c.pix_id AND i.person_id IS NOT NULL \
         WHERE c.issuer = $1 AND c.value = $2 AND c.pix_id <> ALL ($3))",
    )
    .bind(&identifier.system)
    .bind(&identifier.value)
    .bind(named)
    .fetch_one(&mut *conn)
    .await?)
}

/// Makes the claims of the patients `named` those of `claims`: one that stands already
/// keeps its time, and an erased patient has none.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn keep(
    conn: &mut PgConnection,
    named: &[String],
    claims: &BTreeSet<Claim>,
) -> Result<(), StorageError> {
    let ids: Vec<Uuid> = claims.iter().map(|_| Uuid::now_v7()).collect();
    let issuers: Vec<&str> = claims.iter().map(|one| one.issuer.as_str()).collect();
    let values: Vec<&str> = claims.iter().map(|one| one.value.as_str()).collect();
    let patients: Vec<&str> = claims.iter().map(|one| one.pix.as_str()).collect();
    let types: Vec<&str> = claims
        .iter()
        .map(|one| one.identifier_type.as_str())
        .collect();
    sqlx::query(
        "DELETE FROM pmir_number_claim c WHERE c.pix_id = ANY ($1) AND NOT EXISTS ( \
           SELECT FROM unnest($2::text[], $3::text[], $4::text[]) AS w (issuer, value, pix_id) \
            WHERE (w.issuer, w.value, w.pix_id) = (c.issuer, c.value, c.pix_id))",
    )
    .bind(named)
    .bind(&issuers)
    .bind(&values)
    .bind(&patients)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO pmir_number_claim (id, issuer, value, pix_id, identifier_type) \
         SELECT w.* FROM unnest($1::uuid[], $2::text[], $3::text[], $4::text[], $5::text[]) \
                AS w (id, issuer, value, pix_id, identifier_type) \
          WHERE NOT EXISTS (SELECT FROM pmir_identity i WHERE i.pix_id = w.pix_id \
                AND i.erased_at IS NOT NULL AND i.person_id IS NULL) \
         ON CONFLICT (issuer, value, pix_id) DO NOTHING",
    )
    .bind(&ids)
    .bind(&issuers)
    .bind(&values)
    .bind(&patients)
    .bind(&types)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The `DV_IDENTIFIER` type the claims of `identifier` were kept with; `None` without one.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn claimed_type(
    conn: &mut PgConnection,
    identifier: &Identifier,
) -> Result<Option<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT identifier_type FROM pmir_number_claim WHERE issuer = $1 AND value = $2 \
         ORDER BY id LIMIT 1",
    )
    .bind(&identifier.system)
    .bind(&identifier.value)
    .fetch_optional(&mut *conn)
    .await?)
}

/// `stated` without the numbers its patient waits for while another one has them: the
/// store differs from the Registry in none of these.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn without_claimed(
    conn: &mut PgConnection,
    stated: &FeedEvent,
) -> Result<FeedEvent, StorageError> {
    let claimed: Vec<(String, String)> = sqlx::query_as(concat!(
        "SELECT c.issuer, c.value FROM pmir_number_claim c WHERE c.pix_id = $1 AND ",
        kept!()
    ))
    .bind(&stated.id)
    .fetch_all(&mut *conn)
    .await?;
    let mut stated = stated.clone();
    stated.identifiers.retain(|identifier| {
        !claimed
            .iter()
            .any(|(issuer, value)| *issuer == identifier.system && *value == identifier.value)
    });
    Ok(stated)
}

impl FerroEhrService {
    /// Reads back from `registry` each patient who is left alone with a number, so what it
    /// states of them gives it to them; how many it asked about.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer; the next look
    /// asks again.
    pub async fn pmir_give_numbers(&self, registry: &Subscription) -> Result<usize, ReadBackError> {
        let left: Vec<String> = {
            let mut conn = acquire(&self.demographic_pool)
                .await
                .map_err(ServiceError::from)?;
            // NOTE: our own design (#8857), a patient without a PERSON has no record a number
            // could open, so they wait only while it opens another one's.
            sqlx::query(concat!(
                "DELETE FROM pmir_number_claim c WHERE NOT EXISTS (SELECT FROM pmir_identity i \
                   WHERE i.pix_id = c.pix_id AND i.person_id IS NOT NULL) AND NOT ",
                kept!()
            ))
            .execute(&mut *conn)
            .await?;
            sqlx::query_scalar(concat!(
                "SELECT DISTINCT c.pix_id FROM pmir_number_claim c \
                  WHERE NOT EXISTS (SELECT FROM pmir_number_claim o WHERE o.issuer = c.issuer \
                        AND o.value = c.value AND o.pix_id <> c.pix_id) \
                    AND NOT EXISTS (SELECT FROM pmir_message m WHERE m.state = 'received' \
                        AND m.identities && ARRAY[c.pix_id]) AND NOT ",
                kept!(),
                " ORDER BY c.pix_id"
            ))
            .fetch_all(&mut *conn)
            .await?
        };
        for patient in &left {
            let mut conn = self
                .recorded_conn(&self.demographic_pool)
                .await
                .map_err(ServiceError::from)?;
            let mut tx = conn.begin().await?;
            if self.make_up(&mut tx, registry, patient).await? != Some(true) {
                continue;
            }
            // NOTE: our own design (#8857), nothing to work in: the Registry states it for them no more.
            sqlx::query(concat!(
                "DELETE FROM pmir_number_claim c WHERE c.pix_id = $1 \
                   AND NOT EXISTS (SELECT FROM pmir_message m WHERE m.state = 'received' \
                        AND m.identities && ARRAY[c.pix_id]) AND NOT ",
                kept!()
            ))
            .bind(patient)
            .execute(&mut *tx)
            .await?;
            self.commit_act_recorded(tx, Vec::new()).await?;
        }
        Ok(left.len())
    }

    /// The numbers of more than one patient, as the party store holds them.
    async fn numbers(&self) -> Result<Vec<Row>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(sqlx::query_as(NUMBERS)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?)
    }

    /// The records each number of `rows` opens, with the subject reference of each.
    async fn opened(&self, rows: &[Row]) -> Result<Vec<Vec<(EhrSubject, EhrId)>>, ServiceError> {
        let mut opened = Vec::with_capacity(rows.len());
        for row in rows {
            let mut records = Vec::new();
            if let Some(person) = row.person {
                let declared = self.subject_references(&[person]).await?;
                let cased: BTreeSet<EhrSubject> = declared
                    .into_keys()
                    .flat_map(|EhrSubject { namespace, id }| {
                        [id.to_lowercase(), id.to_uppercase(), id]
                            .map(|id| EhrSubject::new(namespace.as_str(), id))
                    })
                    .collect();
                let cased: Vec<EhrSubject> = cased.into_iter().collect();
                records.extend(ehrs_of_subjects(&self.pool, &cased).await?);
            }
            opened.push(records);
        }
        Ok(opened)
    }

    /// The records a number of more than one patient opens, as whoever reads one is told
    /// of it. Counts those numbers.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer.
    pub(super) async fn doubts_of_numbers(&self) -> Result<Vec<Doubt>, ServiceError> {
        let rows = self.numbers().await?;
        crate::telemetry::metrics::metrics()
            .pmir_numbers_of_two
            .record(u64::try_from(rows.len()).unwrap_or(u64::MAX), &[]);
        let opened = self.opened(&rows).await?;
        Ok(rows
            .iter()
            .zip(opened)
            .flat_map(|(row, records)| {
                records.into_iter().map(move |(subject, _)| Doubt {
                    question: row.id,
                    namespace: subject.namespace,
                    value: subject.id.to_lowercase(),
                    standing: Standing::Own,
                    since: row.since.to_jiff(),
                })
            })
            .collect())
    }

    /// The numbers the Registry states for more than one patient, the oldest first.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer.
    pub(super) async fn numbers_of_two(&self) -> Result<Vec<NumberOfTwo>, ServiceError> {
        let rows = self.numbers().await?;
        let opened = self.opened(&rows).await?;
        Ok(rows
            .into_iter()
            .zip(opened)
            .map(|(row, records)| {
                let records: BTreeSet<EhrId> = records.into_iter().map(|(_, ehr)| ehr).collect();
                NumberOfTwo {
                    domain: row.issuer,
                    since: row.since.to_jiff(),
                    opens_for: row.holder,
                    ehr_ids: records.into_iter().collect(),
                    also_stated_for: row.claimants,
                }
            })
            .collect())
    }
}
