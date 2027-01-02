// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number the Registry states for two patients at once (#8857).
//!
//! `FerroPIX` states one so after a steward took a record out of a person and both carry
//! the number of an authoritative domain. The number stays with the patient whose
//! `PERSON` carries it and opens that record as before, so one typing error at one
//! source closes nobody's record; who may read the record of either one is told. Each other
//! patient has a row of `party.pmir_number_claim` until the Registry states the number for
//! one of them alone, one without a `PERSON` too: it can open another one's record. Once
//! nobody else with a `PERSON` has it, the one who is left is read back from the Registry,
//! and that message gives it to them. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's
//! handling to its capabilities: our own design.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::read_back::{MadeUp, ReadBackError};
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

/// The claims `c` of a patient with a `PERSON` whose number nobody else with one has.
macro_rules! left_alone {
    () => {
        concat!(
            // NOTE: our own design (#8857), a patient without a PERSON has no record a number could
            // open, so they keep it from nobody; their row stays for the notice on the other's.
            "FROM pmir_number_claim c \
               JOIN pmir_identity p ON p.pix_id = c.pix_id AND p.person_id IS NOT NULL \
              WHERE NOT EXISTS (SELECT FROM pmir_number_claim o \
                     JOIN pmir_identity q ON q.pix_id = o.pix_id AND q.person_id IS NOT NULL \
                    WHERE o.issuer = c.issuer AND o.value = c.value AND o.pix_id <> c.pix_id) \
                AND NOT ",
            kept!()
        )
    };
}

/// How many patients in a row the Registry may leave without an answer before a look ends:
/// it is down then, and not only silent about one of them.
pub(super) const IN_A_ROW: usize = 3;

/// Why the Registry did not settle whether a patient has a number they wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    /// The Registry did not answer.
    RegistrySilent,
    /// It has the patient not in use.
    PatientUnknown,
    /// What it answered about the patient does not read.
    AnswerUnreadable,
    /// It stated the patient, and nothing that reads of one they lead to.
    RelatedUnanswered,
    /// What it stated was refused here and waits for an operator.
    ReadBackRefused,
    /// It does not know the domain of the number.
    DomainUnknown,
}

impl Held {
    /// The code the store and the list hold.
    pub(super) const fn code(self) -> &'static str {
        match self {
            Self::RegistrySilent => "registry-silent",
            Self::PatientUnknown => "patient-unknown",
            Self::AnswerUnreadable => "answer-unreadable",
            Self::RelatedUnanswered => "related-unanswered",
            Self::ReadBackRefused => "read-back-refused",
            Self::DomainUnknown => "domain-unknown",
        }
    }
}

/// A claim the Registry was asked about, as the party store holds it.
#[derive(sqlx::FromRow)]
struct WaitsAlone {
    issuer: String,
    pix_id: String,
    since: jiff_sqlx::Timestamp,
    asked: i32,
    ask_at: jiff_sqlx::Timestamp,
    reason: String,
}

/// A patient who waits for a number nobody else has any more, as an operator reads it: never
/// the number itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NumberToGive {
    /// The domain of the number.
    pub domain: String,
    /// The Registry's `Patient.id` of the patient.
    pub patient: String,
    /// Since when they wait for it.
    pub since: jiff::Timestamp,
    /// How often the Registry was asked without settling it.
    pub asked: i32,
    /// When it is asked again at the earliest.
    pub asked_again_at: jiff::Timestamp,
    /// Why they still wait: `registry-silent`, `patient-unknown`, `answer-unreadable`,
    /// `related-unanswered`, `read-back-refused` or `domain-unknown`.
    pub reason: String,
}

/// A patient the Registry did not settle a number of two for, as an operator reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotSettled {
    /// The Registry's `Patient.id` of the patient.
    pub patient: String,
    /// Why it did not: a reason of [`NumberToGive`].
    pub reason: String,
    /// How often it was asked.
    pub asked: i32,
    /// When it is asked again at the earliest.
    pub asked_again_at: jiff::Timestamp,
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
    /// Those of them the Registry was asked about without settling it, and why.
    pub not_settled: Vec<NotSettled>,
    /// What a caller gets who has the number and nothing else, a contact point or a partner
    /// that attests care ([`FerroEhrService::stated_patient`]).
    pub by_number_alone: &'static str,
}

/// One number of more than one patient as the party store holds it.
#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    issuer: String,
    since: jiff_sqlx::Timestamp,
    claimants: Vec<String>,
    reasons: Vec<Option<String>>,
    asked: Vec<i32>,
    ask_at: Vec<jiff_sqlx::Timestamp>,
    waiting: Vec<Uuid>,
    person: Option<Uuid>,
    holder: Option<String>,
}

/// The numbers of more than one patient of whom one has a `PERSON`, oldest first.
const NUMBERS: &str = "SELECT (array_agg(c.id ORDER BY c.id))[1] AS id, c.issuer, \
       min(c.since) AS since, array_agg(c.pix_id ORDER BY c.pix_id) AS claimants, \
       array_agg(c.reason ORDER BY c.pix_id) AS reasons, \
       array_agg(c.asked ORDER BY c.pix_id) AS asked, \
       array_agg(c.ask_at ORDER BY c.pix_id) AS ask_at, \
       array_remove(array_agg(w.person_id), NULL) AS waiting, \
       h.person_id AS person, h.pix_id AS holder \
     FROM pmir_number_claim c \
       LEFT JOIN pmir_identity w ON w.pix_id = c.pix_id \
       LEFT JOIN LATERAL (SELECT b.holder_id AS person_id, i.pix_id \
           FROM binding_patient_identifier b \
           LEFT JOIN pmir_identity i ON i.person_id = b.holder_id \
          WHERE b.issuer = c.issuer AND b.value = c.value AND b.lifecycle_state IN ('532', '553') \
          ORDER BY i.merged_into IS NOT NULL, i.pix_id LIMIT 1) h ON true \
     GROUP BY c.issuer, c.value, h.person_id, h.pix_id \
     HAVING h.person_id IS NOT NULL OR (count(*) > 1 AND count(w.person_id) > 0) \
     ORDER BY 3, 1";

/// Those of the claimants of `row` the Registry did not settle it for.
fn not_settled(row: &Row) -> Vec<NotSettled> {
    let asked = row.asked.iter().zip(&row.ask_at);
    let claims = row.claimants.iter().zip(&row.reasons).zip(asked);
    claims
        .filter_map(|((patient, reason), (asked, ask_at))| {
            Some(NotSettled {
                patient: patient.clone(),
                reason: reason.clone()?,
                asked: *asked,
                asked_again_at: ask_at.to_jiff(),
            })
        })
        .collect()
}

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

/// Whether the Registry states the number `value` of the domain `issuer` for a patient
/// beside the one it is of here, or for two who wait for it.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(in crate::service) async fn is_of_more_than_one(
    conn: &mut PgConnection,
    issuer: &str,
    value: &str,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pmir_number_claim c WHERE c.issuer = $1 AND c.value = $2 \
            AND (EXISTS (SELECT FROM binding_patient_identifier b WHERE b.issuer = c.issuer \
                    AND b.value = c.value AND b.lifecycle_state IN ('532', '553')) \
              OR EXISTS (SELECT FROM pmir_number_claim o WHERE o.issuer = c.issuer \
                    AND o.value = c.value AND o.pix_id <> c.pix_id)))",
    )
    .bind(issuer)
    .bind(value)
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
    let issuers: Vec<&str> = claims.iter().map(|one| one.issuer.as_str()).collect();
    let values: Vec<&str> = claims.iter().map(|one| one.value.as_str()).collect();
    let patients: Vec<&str> = claims.iter().map(|one| one.pix.as_str()).collect();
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
    add(conn, claims).await
}

/// Adds `claims` to those that stand: one that stands already keeps its time and loses the
/// reason it was not settled for, and an erased patient gets none.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn add(
    conn: &mut PgConnection,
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
        "INSERT INTO pmir_number_claim (id, issuer, value, pix_id, identifier_type) \
         SELECT w.* FROM unnest($1::uuid[], $2::text[], $3::text[], $4::text[], $5::text[]) \
                AS w (id, issuer, value, pix_id, identifier_type) \
          WHERE NOT EXISTS (SELECT FROM pmir_identity i WHERE i.pix_id = w.pix_id \
                AND i.erased_at IS NOT NULL AND i.person_id IS NULL) \
         ON CONFLICT (issuer, value, pix_id) DO UPDATE \
           SET reason = NULL, asked = 0, ask_at = now() \
         WHERE pmir_number_claim.reason IS NOT NULL",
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

/// Has the Registry asked about the numbers `patient` waits for after a minute, each time
/// after twice as long up to an hour, and notes why they wait. With `number`, a domain and a
/// value, about that one alone.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn later(
    tx: &mut PgConnection,
    patient: &str,
    number: Option<(&str, &str)>,
    held: Held,
) -> Result<(), StorageError> {
    let (issuer, value) = number.unzip();
    sqlx::query(
        "UPDATE pmir_number_claim SET reason = $2, asked = asked + 1, \
                ask_at = now() + least(interval '1 hour', \
                                       interval '1 minute' * power(2, least(asked, 6))) \
          WHERE pix_id = $1 AND ask_at <= now() \
            AND ($3::text IS NULL OR (issuer, value) = ($3, $4))",
    )
    .bind(patient)
    .bind(held.code())
    .bind(issuer)
    .bind(value)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Notes that the Registry answered: it states `number`, a domain and a value, for `patient`.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn settled(
    tx: &mut PgConnection,
    patient: &str,
    number: (&str, &str),
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE pmir_number_claim SET reason = NULL, asked = 0, ask_at = now() \
          WHERE pix_id = $1 AND issuer = $2 AND value = $3 AND reason IS NOT NULL",
    )
    .bind(patient)
    .bind(number.0)
    .bind(number.1)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

impl FerroEhrService {
    /// Reads back from `registry` each patient who is left alone with a number and is due,
    /// so what it states of them gives it to them; how many it asked about. One it does not
    /// settle is asked about again later, and the others meanwhile.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the store does not answer, or the Registry for none of
    /// three patients in a row; the next look goes on with the others.
    pub async fn pmir_give_numbers(&self, registry: &Subscription) -> Result<usize, ReadBackError> {
        let left: Vec<String> = {
            let mut conn = acquire(&self.demographic_pool)
                .await
                .map_err(ServiceError::from)?;
            sqlx::query_scalar(concat!(
                "SELECT c.pix_id ",
                left_alone!(),
                " AND c.ask_at <= now() AND NOT EXISTS (SELECT FROM pmir_message m \
                      WHERE m.state = 'received' AND m.identities && ARRAY[c.pix_id]) \
                  GROUP BY c.pix_id ORDER BY min(c.ask_at), c.pix_id"
            ))
            .fetch_all(&mut *conn)
            .await?
        };
        let mut silent = 0;
        for patient in &left {
            match self.give_number(registry, patient).await {
                Ok(()) => silent = 0,
                Err(ReadBackError::Registry(error)) => {
                    self.ask_later(patient, Held::RegistrySilent).await?;
                    silent += 1;
                    if silent == IN_A_ROW {
                        return Err(error.into());
                    }
                    tracing::warn!(
                        error = %crate::error::ErrorChain::new(&error),
                        "the Registry did not answer for a patient left alone with a number; the \
                         others are asked about, and this one later"
                    );
                }
                Err(error) => return Err(error),
            }
        }
        Ok(left.len())
    }

    /// Reads `patient` back from `registry` and ends their claim when it states the number
    /// for them no more.
    async fn give_number(
        &self,
        registry: &Subscription,
        patient: &str,
    ) -> Result<(), ReadBackError> {
        let mut conn = self
            .recorded_conn(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let mut tx = conn.begin().await?;
        match self.make_up(&mut tx, registry, patient).await? {
            MadeUp::Agrees => {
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
            }
            MadeUp::Stored => {}
            MadeUp::Refused => later(&mut tx, patient, None, Held::ReadBackRefused).await?,
            MadeUp::Unanswered(held) => later(&mut tx, patient, None, held).await?,
            MadeUp::Overtaken => return Ok(()),
        }
        self.commit_act_recorded(tx, Vec::new()).await?;
        Ok(())
    }

    /// Has the Registry asked about `patient` later, in a transaction of its own.
    async fn ask_later(&self, patient: &str, held: Held) -> Result<(), ReadBackError> {
        let mut conn = self
            .recorded_conn(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let mut tx = conn.begin().await?;
        later(&mut tx, patient, None, held).await?;
        self.commit_act_recorded(tx, Vec::new()).await?;
        Ok(())
    }

    /// The patients left alone with a number the Registry was asked about without settling
    /// it, the longest waiting first.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn numbers_to_give(&self) -> Result<Vec<NumberToGive>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let rows: Vec<WaitsAlone> = sqlx::query_as(concat!(
            "SELECT c.issuer, c.pix_id, c.since, c.asked, c.ask_at, c.reason ",
            left_alone!(),
            " AND c.reason IS NOT NULL ORDER BY c.since, c.id"
        ))
        .fetch_all(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        Ok(rows
            .into_iter()
            .map(|row| NumberToGive {
                domain: row.issuer,
                patient: row.pix_id,
                since: row.since.to_jiff(),
                asked: row.asked,
                asked_again_at: row.ask_at.to_jiff(),
                reason: row.reason,
            })
            .collect())
    }

    /// The numbers of more than one patient, as the party store holds them.
    async fn numbers(&self) -> Result<Vec<Row>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(sqlx::query_as(NUMBERS)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?)
    }

    /// The records of each `PERSON` of `rows`, with the subject reference of each, in one
    /// read of each store however many numbers there are.
    async fn records_by_person(
        &self,
        rows: &[Row],
    ) -> Result<BTreeMap<Uuid, Vec<(EhrSubject, EhrId)>>, ServiceError> {
        let persons: BTreeSet<Uuid> = rows
            .iter()
            .flat_map(|row| row.person.iter().chain(&row.waiting))
            .copied()
            .collect();
        let mut records: BTreeMap<Uuid, Vec<(EhrSubject, EhrId)>> = BTreeMap::new();
        if persons.is_empty() {
            return Ok(records);
        }
        let persons: Vec<Uuid> = persons.into_iter().collect();
        let mut owners: BTreeMap<EhrSubject, Uuid> = BTreeMap::new();
        for (EhrSubject { namespace, id }, person) in self.subject_references(&persons).await? {
            for id in [id.to_lowercase(), id.to_uppercase(), id] {
                owners.insert(EhrSubject::new(namespace.as_str(), id), person);
            }
        }
        let subjects: Vec<EhrSubject> = owners.keys().cloned().collect();
        for (subject, ehr) in ehrs_of_subjects(&self.pool, &subjects).await? {
            if let Some(person) = owners.get(&subject) {
                records.entry(*person).or_default().push((subject, ehr));
            }
        }
        Ok(records)
    }

    /// The records of each patient of a number that opens one of them, as whoever reads
    /// one is told of it: a document of one can stand in the record of the other. Counts
    /// the numbers of more than one patient.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer.
    pub(super) async fn doubts_of_numbers(&self) -> Result<Vec<Doubt>, ServiceError> {
        let rows = self.numbers().await?;
        crate::telemetry::metrics::metrics()
            .pmir_numbers_of_two
            .record(u64::try_from(rows.len()).unwrap_or(u64::MAX), &[]);
        let records = self.records_by_person(&rows).await?;
        let mut doubts = Vec::new();
        for row in rows.iter().filter(|row| row.person.is_some()) {
            for person in row.person.iter().chain(&row.waiting) {
                let theirs = records.get(person).into_iter().flatten();
                doubts.extend(theirs.map(|(subject, _)| Doubt {
                    question: row.id,
                    namespace: subject.namespace.clone(),
                    value: subject.id.to_lowercase(),
                    standing: Standing::Own,
                    since: row.since.to_jiff(),
                }));
            }
        }
        Ok(doubts)
    }

    /// The numbers the Registry states for more than one patient, the oldest first.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer.
    pub(super) async fn numbers_of_two(&self) -> Result<Vec<NumberOfTwo>, ServiceError> {
        let rows = self.numbers().await?;
        let records = self.records_by_person(&rows).await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let not_settled = not_settled(&row);
                let opened = row.person.and_then(|person| records.get(&person));
                let ehrs: BTreeSet<EhrId> =
                    opened.into_iter().flatten().map(|(_, ehr)| *ehr).collect();
                NumberOfTwo {
                    domain: row.issuer,
                    since: row.since.to_jiff(),
                    opens_for: row.holder,
                    ehr_ids: ehrs.into_iter().collect(),
                    not_settled,
                    also_stated_for: row.claimants,
                    by_number_alone: "refused",
                }
            })
            .collect())
    }
}
