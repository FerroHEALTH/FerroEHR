// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The records a pseudonym in question concerns (#8840): what the clinical store is
//! told of them, what an operator is shown, and when a question is forgotten.
//!
//! The same look tells it of the records a number of two patients opens (`number`), and of those
//! a merge or a pseudonym that waits for an administrator keeps apart (`waits`).
//!
//! The questions stand in the party store (`question`). The party store is
//! read first and the clinical store written after it, never both at once, so each
//! message that changes a question is followed by a look, and so is the erasure of a party,
//! every start and every round of the applier, which also sees what the erasure of an EHR
//! leaves behind. No specification governs it: our own design.

pub(super) mod answer;
mod asked;
mod back;
pub mod decision;
pub mod sorting;
mod waits;

use std::collections::{BTreeMap, BTreeSet};

use opentelemetry::KeyValue;
use serde::Serialize;
use sqlx::Connection as _;
use uuid::Uuid;

use super::body::SubjectRef;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::party_binding::grants::caller::subject::opens;
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::storage::marked_after_move::open_on_copies;
use crate::storage::record_doubt::{self, Doubt, Standing};
use crate::storage::subject_ehrs::ehrs_of_subjects;
use crate::telemetry::metrics::OTHER_PATIENT_RESTRICTED;

/// What a person has to do about a record a pseudonym was in question for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToDo {
    /// Nobody knows yet whose it is: a steward of the Registry answers it.
    Open,
    /// Nobody can tell whose it is: somebody moves its documents.
    NobodyCanTell,
    /// The Registry named its patient, and the message that says so is not applied: a retry
    /// of it, or a newer message about that patient, opens the record.
    AnswerNotApplied,
    /// Its patient is known and has a sign-in or a representative: an administrator approves
    /// the pseudonym, which the list shows under `waiting`.
    WaitsForApproval,
    /// It is of a patient who was erased while nobody knew that.
    StillToErase,
    /// A document that was moved out of it stands in it again after a restore: somebody moves
    /// it again, deletes it or says that it belongs there.
    StandsAgain,
    /// Its doubt is over, and a document that left it, or came back, has a mark that is still to
    /// set on its copy: `record-in-doubt` names it.
    MarksNotOnCopies,
}

/// A document that was moved out of a record and stands in it again after a restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentBack {
    /// The document.
    pub object_id: Uuid,
    /// Where it had gone before the restore; absent once that record is erased.
    #[serde(flatten)]
    pub went: Option<Went>,
}

/// Where a document had gone before a restore brought it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Went {
    /// The record.
    pub went_to: EhrId,
    /// The version it was there, which a restore of that record lost with it.
    pub became: String,
}

/// A record whose pseudonym was taken from a patient and that waits for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecordInDoubt {
    /// The record.
    pub ehr_id: EhrId,
    /// What it waits for.
    pub to_do: ToDo,
    /// How many documents have a mark that is still to set on their copy.
    pub not_on_copies: i64,
    /// Since when that holds.
    pub since: jiff::Timestamp,
    /// The Registry's `Patient.id`s of the patients it can be of.
    pub patients: Vec<String>,
    /// Whether the Registry said so, or left the pseudonym out without a word.
    pub stated: bool,
    /// Whether the record stays open for its patient while another one it can be of has a
    /// restriction in force.
    pub other_patient_restricted: bool,
    /// The documents of it that were moved out and stand in it again after a restore, also of a
    /// record that waits for something else first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub documents: Vec<DocumentBack>,
}

/// The key of the advisory lock one look holds over all replicas.
const LOOK_LOCK: i64 = 0x706d_6964;

/// The look of this replica, so that those that wait for one hold no connection.
static LOOKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// One question as the party store holds it.
#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    namespace: String,
    value: String,
    /// The state it is stored with, `unnamed` for an answer that says whose it is not, and
    /// nothing yet of whose it is, and `emptied` once an operator said that the documents of
    /// one nobody can place are moved.
    state: String,
    patients: Vec<String>,
    since: jiff_sqlx::Timestamp,
    stated: bool,
    /// The `PERSON`s of the patients it can be of; of its patient alone once the answer
    /// named them.
    persons: Vec<Uuid>,
    /// Whether the Registry still knows the patient it opens for, so that their own word can
    /// come; `None` when it opens for nobody. The `PERSON` of a patient an answer here says it
    /// is not of does not count: it opens for them no more.
    known: Option<bool>,
    /// Whether whoever it can be of, or is of, was erased.
    erased: bool,
    /// When somebody said that the documents of it are moved, while that holds.
    emptied_at: Option<jiff_sqlx::Timestamp>,
    /// Whether the pseudonym waits for an administrator before its patient's `PERSON`
    /// declares it.
    waits: bool,
}

impl Row {
    /// Of the record `ehr_id` under `subject`, which no question is about.
    fn unasked(ehr_id: EhrId, (namespace, value): SubjectRef) -> Self {
        Self {
            id: ehr_id.0,
            namespace,
            value,
            state: "emptied".to_owned(),
            patients: Vec::new(),
            since: jiff::Timestamp::UNIX_EPOCH.into(),
            stated: false,
            persons: Vec::new(),
            known: None,
            erased: false,
            emptied_at: None,
            waits: false,
        }
    }

    fn subject(&self) -> SubjectRef {
        (self.namespace.clone(), self.value.clone())
    }

    /// Whether its subject reference is one of `subjects`, whose values are in lower case.
    fn is_among(&self, subjects: &BTreeSet<SubjectRef>) -> bool {
        subjects.contains(&(self.namespace.clone(), self.value.to_lowercase()))
    }

    /// What the record under it is to the question.
    fn standing(&self) -> Standing {
        match self.state.as_str() {
            "nobody" => Standing::Nobody,
            _ if self.known.is_none() => Standing::Closed,
            "open" => Standing::Kept,
            "unnamed" if self.known == Some(true) => Standing::Kept,
            _ => Standing::Answered,
        }
    }

    /// What a person has to do about the record; `None` when nothing.
    fn to_do(&self) -> Option<ToDo> {
        match self.state.as_str() {
            "nobody" => Some(ToDo::NobodyCanTell),
            "emptied" => None,
            _ if self.erased => Some(ToDo::StillToErase),
            "open" => Some(ToDo::Open),
            "unnamed" if self.standing() != Standing::Answered => Some(ToDo::Open),
            _ if self.standing() == Standing::Closed && self.waits => Some(ToDo::WaitsForApproval),
            _ if self.standing() == Standing::Closed => Some(ToDo::AnswerNotApplied),
            _ => None,
        }
    }
}

/// The questions, oldest first.
const QUESTIONS: &str = concat!(
    "SELECT q.id, q.namespace, q.value, q.patients, q.since, q.stated, \
       CASE WHEN q.state = 'decided' AND q.holder_pix IS NULL THEN 'unnamed' \
            WHEN q.emptied THEN 'emptied' ELSE q.state END AS state, \
       ARRAY(SELECT i.person_id FROM pmir_identity i \
              WHERE i.person_id IS NOT NULL AND i.pix_id = ANY (CASE \
                WHEN q.state = 'decided' AND q.holder_pix IS NOT NULL THEN ARRAY[q.holder_pix] \
                WHEN q.state = 'decided' THEN ARRAY(SELECT unnest(q.patients) EXCEPT SELECT unnest(q.without)) \
                ELSE q.patients END)) AS persons, \
       (SELECT bool_or(EXISTS (SELECT FROM pmir_identity i WHERE i.person_id = r.holder_id)) \
          FROM binding_record_subject r \
         WHERE r.namespace = q.namespace AND lower(r.subject_id) = lower(q.value) AND ",
    opens!(),
    ") AS known, \
       (SELECT coalesce(bool_and(i.erased_at IS NOT NULL AND i.person_id IS NULL), false) \
          FROM unnest(CASE WHEN q.holder_pix IS NOT NULL THEN ARRAY[q.holder_pix] \
                 WHEN q.state = 'decided' THEN ARRAY(SELECT unnest(q.patients) EXCEPT SELECT unnest(q.without)) \
                 ELSE q.patients END) p (pix) \
               LEFT JOIN pmir_identity i ON i.pix_id = p.pix) AS erased, \
       CASE WHEN q.emptied THEN (SELECT max(d.decided_at) FROM pmir_question_decision d \
             WHERE d.question = q.id AND d.decision = 'empty') END AS emptied_at, \
       EXISTS (SELECT FROM pmir_waiting w WHERE w.pix_id = q.holder_pix \
            AND w.namespace = q.namespace AND lower(w.value) = lower(q.value)) AS waits \
     FROM pmir_question q ORDER BY q.id"
);

impl FerroEhrService {
    /// Tells the clinical store which records the open questions concern, forgets the
    /// questions nobody has to answer any more, and counts what waits for a person.
    ///
    /// One look runs at a time over all replicas, so none writes what an older one read.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer; the next look does it.
    pub async fn settle_records_in_doubt(&self) -> Result<(), ServiceError> {
        let _here = LOOKING.lock().await;
        let mut conn = acquire(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(LOOK_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        self.look_into_the_doubt().await?;
        // NOTE: our own design (#5762), this transaction holds the lock of the look and writes no
        // row.
        tx.commit().await.map_err(StorageError::from)?;
        Ok(())
    }

    /// The look of [`Self::settle_records_in_doubt`], which holds the lock.
    ///
    /// # Errors
    /// As [`Self::settle_records_in_doubt`].
    async fn look_into_the_doubt(&self) -> Result<(), ServiceError> {
        let mut rows = self.questions().await?;
        self.open_what_came_back(&mut rows).await?;
        let mut owners: BTreeMap<Uuid, Vec<SubjectRef>> = BTreeMap::new();
        let persons: Vec<Uuid> = rows
            .iter()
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
            if !recorded
                && (row.erased || matches!(row.state.as_str(), "unnamed" | "nobody" | "emptied"))
            {
                forgotten.push(row.id);
                continue;
            }
            // NOTE: our own design (#8847), nothing of a patient stands in it any more, so it
            // concerns neither of them; the question stays, as the Registry says it again.
            if row.state == "emptied" {
                continue;
            }
            let doubt = |namespace: &str, value: &str, standing: Standing| Doubt {
                question: row.id,
                namespace: namespace.to_owned(),
                value: value.to_lowercase(),
                standing,
                since: row.since.to_jiff(),
            };
            let standing = row.standing();
            let others = match standing {
                Standing::Answered => Standing::Holder,
                _ => Standing::Own,
            };
            doubts.insert(doubt(&row.namespace, &row.value, standing));
            if !recorded {
                continue;
            }
            let itself = (row.namespace.clone(), row.value.to_lowercase());
            for theirs in row.persons.iter().filter_map(|person| owners.get(person)) {
                // Another record of the patient who keeps this one is in no doubt by it.
                let others = match standing {
                    Standing::Kept if theirs.contains(&itself) => Standing::Holder,
                    _ => others,
                };
                for subject in theirs.iter().filter(|subject| **subject != itself) {
                    doubts.insert(doubt(&subject.0, &subject.1, others));
                }
            }
        }
        doubts.extend(self.doubts_of_numbers().await?);
        doubts.extend(self.doubts_of_waiting().await?);
        let back = {
            let mut conn = acquire(&self.pool).await?;
            record_doubt::replace(&mut conn, &doubts).await?
        };
        self.follow_restrictions().await?;
        if !forgotten.is_empty() {
            let mut conn = acquire(&self.demographic_pool).await?;
            // The record is gone, so what was decided on it keeps nothing that can name its patient.
            sqlx::query(
                "WITH gone AS (DELETE FROM pmir_question WHERE id = ANY ($1) RETURNING id) \
                 UPDATE pmir_question_decision d SET patient = NULL, reason = '' \
                   FROM gone WHERE d.question = gone.id",
            )
            .bind(&forgotten)
            .execute(&mut *conn)
            .await
            .map_err(StorageError::from)?;
        }
        self.count_what_waits(&rows, &held, back).await
    }

    /// Sets the gauge of the records a person has to do something about: those of `rows` that
    /// are among `held`, and those of `back`, which a moved document stands in again. One that
    /// waits for both counts once.
    async fn count_what_waits(
        &self,
        rows: &[Row],
        held: &BTreeSet<SubjectRef>,
        back: BTreeSet<SubjectRef>,
    ) -> Result<(), ServiceError> {
        let beside = {
            let mut conn = acquire(&self.pool).await?;
            record_doubt::beside_a_restriction(&mut conn).await?
        };
        let waits = |row: &&Row| row.to_do().is_some() && held.contains(&row.subject());
        let mut alone = back;
        for row in rows.iter().filter(waits) {
            alone.remove(&(row.namespace.clone(), row.value.to_lowercase()));
        }
        for restricted in [false, true] {
            let waiting = rows
                .iter()
                .filter(waits)
                .filter(|row| row.is_among(&beside) == restricted)
                .count();
            let alone = if restricted { 0 } else { alone.len() };
            crate::telemetry::metrics::metrics()
                .pmir_records_in_doubt
                .record(
                    u64::try_from(waiting.saturating_add(alone)).unwrap_or(u64::MAX),
                    &[KeyValue::new(OTHER_PATIENT_RESTRICTED, restricted)],
                );
        }
        Ok(())
    }

    /// Opens the doubt about each of `rows` again whose record a person said is empty, and
    /// where a document stands that was written before they did: a restored store has those
    /// that were moved (#8864). One written since is of a record nobody asks about.
    async fn open_what_came_back(&self, rows: &mut [Row]) -> Result<(), ServiceError> {
        let (said, records): (Vec<_>, Vec<SubjectRef>) = rows
            .iter()
            .filter(|row| row.state == "emptied")
            .filter_map(|row| Some((row.emptied_at?, row.subject())))
            .unzip();
        if said.is_empty() {
            return Ok(());
        }
        let back = {
            let mut conn = acquire(&self.pool).await?;
            record_doubt::with_a_document_before(&mut conn, &records, &said).await?
        };
        for row in rows.iter_mut().filter(|row| row.state == "emptied") {
            if !back.contains(&row.subject()) {
                continue;
            }
            let mut conn = acquire(&self.demographic_pool).await?;
            sqlx::query("UPDATE pmir_question SET emptied = false WHERE id = $1 AND emptied")
                .bind(row.id)
                .execute(&mut *conn)
                .await
                .map_err(StorageError::from)?;
            "nobody".clone_into(&mut row.state);
            tracing::warn!(
                "a document stands again in a record that was said to be empty, so it is in doubt \
                 again: see `ferroehr pmir list`"
            );
        }
        Ok(())
    }

    /// [`Self::settle_records_in_doubt`] after an act that is done already: a failure
    /// is logged, and the next look does it.
    pub(in crate::service) async fn settle_doubt_after(&self) {
        if let Err(error) = Box::pin(self.settle_records_in_doubt()).await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the records in doubt could not be told; they are looked into again"
            );
        }
    }

    /// Whether a pseudonym was in question for one of the Registry's `identities`.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn has_a_question(&self, identities: &[String]) -> Result<bool, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM pmir_question WHERE patients && $1)")
                .bind(identities)
                .fetch_one(&mut *conn)
                .await
                .map_err(StorageError::from)?,
        )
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
        let beside = {
            let mut conn = acquire(&self.pool).await?;
            record_doubt::beside_a_restriction(&mut conn).await?
        };
        let open = open_on_copies(&self.pool).await?;
        let mut back = self.records_with_a_document_back().await?;
        let mut records: Vec<RecordInDoubt> = rows
            .into_iter()
            .zip(asked)
            .filter_map(|(row, subject)| {
                let not_on_copies = open.get(&row.id).copied().unwrap_or_default();
                let marks = (not_on_copies > 0).then_some(ToDo::MarksNotOnCopies);
                Some(RecordInDoubt {
                    other_patient_restricted: row.is_among(&beside),
                    ehr_id: *held.get(&subject)?,
                    to_do: row.to_do().or(marks)?,
                    not_on_copies,
                    since: row.since.to_jiff(),
                    patients: row.patients,
                    stated: row.stated,
                    documents: Vec::new(),
                })
            })
            .collect();
        for record in &mut records {
            if let Some(both) = back.remove(&record.ehr_id) {
                record.documents = both.documents;
                if record.to_do == ToDo::MarksNotOnCopies {
                    record.to_do = both.to_do;
                }
            }
        }
        records.extend(back.into_values());
        Ok(records)
    }
}
