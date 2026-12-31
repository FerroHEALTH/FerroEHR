// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The records a pseudonym in question concerns (#8840): what the clinical store is
//! told of them, what an operator is shown, and when a question is forgotten.
//!
//! The questions stand in the party store ([`super::question`]). The party store is
//! read first and the clinical store written after it, never both at once, so each
//! message that changes a question is followed by a look, and so is every start and
//! every round of the applier. No specification governs it: our own design.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use uuid::Uuid;

use super::body::SubjectRef;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::storage::record_doubt::{self, Doubt, Standing};
use crate::storage::subject_ehrs::ehrs_of_subjects;

/// What a person has to do about a record a pseudonym was in question for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToDo {
    /// Nobody knows yet whose it is: a steward of the Registry answers it.
    Open,
    /// It is of none of the patients: somebody decides what becomes of it.
    BelongsToNobody,
    /// It is of a patient who was erased while nobody knew that.
    StillToErase,
}

/// A record whose pseudonym was taken from a patient and that waits for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecordInDoubt {
    /// The record.
    pub ehr_id: EhrId,
    /// What it waits for.
    pub to_do: ToDo,
    /// Since when that holds.
    pub since: jiff::Timestamp,
    /// The Registry's `Patient.id`s of the patients it can be of.
    pub patients: Vec<String>,
    /// Whether the Registry said so, or left the pseudonym out without a word.
    pub stated: bool,
}

/// One question as the party store holds it.
#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    namespace: String,
    value: String,
    state: String,
    patients: Vec<String>,
    since: jiff_sqlx::Timestamp,
    stated: bool,
    /// The `PERSON`s of the patients it can be of.
    persons: Vec<Uuid>,
    /// Whether a `PERSON` of one of them declares it.
    declared: bool,
    /// Whether whoever it can be of, or is of, was erased.
    erased: bool,
}

impl Row {
    fn subject(&self) -> SubjectRef {
        (self.namespace.clone(), self.value.clone())
    }

    /// What a person has to do about the record; `None` when nothing.
    fn to_do(&self) -> Option<ToDo> {
        match self.state.as_str() {
            "nobody" => Some(ToDo::BelongsToNobody),
            _ if self.erased => Some(ToDo::StillToErase),
            "open" => Some(ToDo::Open),
            _ => None,
        }
    }
}

/// The questions, oldest first.
const QUESTIONS: &str = "SELECT q.id, q.namespace, q.value, q.state, q.patients, q.since, q.stated, \
       ARRAY(SELECT i.person_id FROM pmir_identity i \
              WHERE i.pix_id = ANY (q.patients) AND i.person_id IS NOT NULL) AS persons, \
       EXISTS (SELECT FROM pmir_identity i JOIN binding_record_subject b ON b.holder_id = i.person_id \
                WHERE i.pix_id = ANY (q.patients) AND b.namespace = q.namespace \
                  AND lower(b.subject_id) = lower(q.value)) AS declared, \
       (SELECT coalesce(bool_and(i.erased_at IS NOT NULL AND i.person_id IS NULL), false) \
          FROM unnest(CASE WHEN q.holder_pix IS NULL THEN q.patients ELSE ARRAY[q.holder_pix] END) p (pix) \
               LEFT JOIN pmir_identity i ON i.pix_id = p.pix) AS erased \
     FROM pmir_question q ORDER BY q.id";

impl FerroEhrService {
    /// Tells the clinical store which records the open questions concern, forgets the
    /// questions nobody has to answer any more, and counts what waits for a person.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer; the next look does it.
    pub async fn settle_records_in_doubt(&self) -> Result<(), ServiceError> {
        let rows = self.questions().await?;
        let mut owners: BTreeMap<Uuid, Vec<SubjectRef>> = BTreeMap::new();
        let persons: Vec<Uuid> = rows
            .iter()
            .filter(|row| row.state == "open")
            .flat_map(|row| row.persons.iter().copied())
            .collect::<BTreeSet<Uuid>>()
            .into_iter()
            .collect();
        if !persons.is_empty() {
            for (subject, person) in self.subject_references(&persons).await? {
                let subject = (subject.namespace, subject.id.to_lowercase());
                owners.entry(person).or_default().push(subject);
            }
        }
        let asked: Vec<SubjectRef> = rows.iter().map(Row::subject).collect();
        let held = {
            let mut conn = acquire(&self.pool).await?;
            record_doubt::with_a_record(&mut conn, &asked).await?
        };
        let mut doubts: BTreeSet<Doubt> = BTreeSet::new();
        let mut forgotten: Vec<Uuid> = Vec::new();
        for row in &rows {
            let recorded = held.contains(&row.subject());
            if !recorded && (row.erased || row.state == "nobody") {
                forgotten.push(row.id);
                continue;
            }
            let doubt = |namespace: &str, value: &str, standing: Standing| Doubt {
                question: row.id,
                namespace: namespace.to_owned(),
                value: value.to_lowercase(),
                standing,
                since: row.since.to_jiff(),
            };
            let standing = match row.state.as_str() {
                "open" if row.declared => Standing::Kept,
                "open" => Standing::Closed,
                "nobody" => Standing::Nobody,
                _ => continue,
            };
            doubts.insert(doubt(&row.namespace, &row.value, standing));
            if standing == Standing::Nobody || !recorded {
                continue;
            }
            let own = row.persons.iter().filter_map(|person| owners.get(person));
            for (namespace, value) in own.flatten() {
                if *namespace != row.namespace || *value != row.value.to_lowercase() {
                    doubts.insert(doubt(namespace, value, Standing::Own));
                }
            }
        }
        {
            let mut conn = acquire(&self.pool).await?;
            record_doubt::replace(&mut conn, &doubts).await?;
        }
        self.follow_restrictions().await?;
        if !forgotten.is_empty() {
            let mut conn = acquire(&self.demographic_pool).await?;
            sqlx::query("DELETE FROM pmir_question WHERE id = ANY ($1)")
                .bind(&forgotten)
                .execute(&mut *conn)
                .await
                .map_err(StorageError::from)?;
        }
        let waiting = rows
            .iter()
            .filter(|row| row.to_do().is_some() && held.contains(&row.subject()))
            .count();
        crate::telemetry::metrics::metrics()
            .pmir_records_in_doubt
            .record(u64::try_from(waiting).unwrap_or(u64::MAX), &[]);
        Ok(())
    }

    /// [`Self::settle_records_in_doubt`] after an act that is done already: a failure
    /// is logged, and the next look does it.
    pub(in crate::service) async fn settle_doubt_after(&self) {
        if let Err(error) = self.settle_records_in_doubt().await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the records in doubt could not be told; they are looked into again"
            );
        }
    }

    /// The questions the party store holds.
    async fn questions(&self) -> Result<Vec<Row>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(sqlx::query_as(QUESTIONS)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?)
    }

    /// The records whose pseudonym was in question and that wait for a person, the
    /// oldest question first.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer.
    pub(super) async fn records_in_doubt(&self) -> Result<Vec<RecordInDoubt>, ServiceError> {
        let rows = self.questions().await?;
        let asked: Vec<EhrSubject> = rows
            .iter()
            .map(|row| EhrSubject::new(row.namespace.as_str(), row.value.as_str()))
            .collect();
        let held: BTreeMap<EhrSubject, EhrId> = ehrs_of_subjects(&self.pool, &asked)
            .await?
            .into_iter()
            .collect();
        Ok(rows
            .into_iter()
            .zip(asked)
            .filter_map(|(row, subject)| {
                Some(RecordInDoubt {
                    ehr_id: *held.get(&subject)?,
                    to_do: row.to_do()?,
                    since: row.since.to_jiff(),
                    patients: row.patients,
                    stated: row.stated,
                })
            })
            .collect())
    }
}
