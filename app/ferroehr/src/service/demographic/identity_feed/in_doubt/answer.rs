// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person answers whose a pseudonym is when the Registry never will (#8847).
//!
//! A Registry without the extension leaves a pseudonym out of a patient's list and says no
//! more, so the question FerroEHR concludes from that silence has nobody to answer it. The
//! answer stands until it is taken back here, or the Registry announces the pseudonym for
//! somebody else or says a word of the question itself. No openEHR spec governs it: our own
//! design.

use sqlx::PgConnection;

use super::super::apply::APPLY_LOCK;
use super::super::body::SubjectRef;
use super::super::read_back::ReadBackError;
use super::super::receive::CHANNEL;
use super::super::subscribe::Subscription;
use super::super::{Identifier, question};
use super::decision::{Decision, Said};
use super::sorting::{REGISTER, SortedRecord};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;

/// Whether the `PERSON` of the identity `i` does not agree with what a person answered to
/// the question `q`: a join, and the first condition behind it. A pseudonym that waits for
/// an administrator before the `PERSON` declares it is no disagreement.
macro_rules! disagrees {
    () => {
        "CROSS JOIN LATERAL (SELECT EXISTS (SELECT 1 FROM binding_record_subject b \
                WHERE b.holder_id = i.person_id AND b.namespace = q.namespace \
                  AND lower(b.subject_id) = lower(q.value)) AS declared) d \
         WHERE q.answer IS NOT NULL \
           AND ((q.holder_pix = i.pix_id AND NOT d.declared \
                 AND NOT EXISTS (SELECT FROM pmir_waiting w WHERE w.pix_id = i.pix_id \
                      AND w.namespace = q.namespace AND lower(w.value) = lower(q.value))) \
             OR (i.pix_id = ANY (q.without) AND d.declared))"
    };
}

impl FerroEhrService {
    /// Says that the record `ehr_id` is of the patient `holder`, the Registry's
    /// `Patient.id` of one of those it can be of, or with `None` that nobody can tell.
    ///
    /// For a patient, they are read back from the Registry before anybody else, and the
    /// message this makes about them gives their `PERSON` the pseudonym, which opens the
    /// record.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for a patient it cannot be of, an empty or overlong
    /// reason or decider, or outside a request naming its operator,
    /// [`ServiceError::NotFound`] for no such record, and [`ServiceError::Conflict`] for a
    /// question the Registry asked or that waits for no answer, a record its patient still
    /// has, or a patient without a `PERSON` here.
    pub async fn answer_record_in_doubt(
        &self,
        ehr_id: EhrId,
        holder: Option<&str>,
        why: (&str, &str),
    ) -> Result<SortedRecord, ServiceError> {
        let said = Said::by(why)?;
        let asked = self.question_about(ehr_id).await?;
        let held = asked.known.is_some();
        if asked.stated || asked.state != "open" || held {
            return Err(ServiceError::conflict(if asked.stated {
                format!("the index asked whose EHR {ehr_id} is: a steward answers it there")
            } else if held {
                format!("EHR {ehr_id} opens for a patient, so nothing is to be answered here")
            } else {
                format!(
                    "nobody asks any more whose EHR {ehr_id} is; `withdraw` takes back an answer \
                     that was given here"
                )
            }));
        }
        if let Some(holder) = holder
            && !asked.patients.iter().any(|one| one == holder)
        {
            return Err(ServiceError::precondition(
                "name in `patient` one of the record's `patients`".to_owned(),
            ));
        }
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let answered = sqlx::query(
            "UPDATE pmir_question SET state = CASE WHEN $2::text IS NULL THEN 'nobody' \
                 ELSE 'decided' END, \
               holder_pix = $2, without = array_remove(patients, $2), since = now(), \
               answer = 'given' \
             WHERE id = $1 AND state = 'open' AND NOT stated \
               AND ($2::text IS NULL OR EXISTS (SELECT 1 FROM pmir_identity i \
                 WHERE i.pix_id = $2 AND i.person_id IS NOT NULL AND i.merged_into IS NULL))",
        )
        .bind(asked.id)
        .bind(holder)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        if answered.rows_affected() == 0 {
            return Err(ServiceError::conflict(format!(
                "that patient has no PERSON here, or somebody has answered whose EHR {ehr_id} is \
                 meanwhile: read it again"
            )));
        }
        let kind = holder.map_or(Decision::Nobody, |_| Decision::Answer);
        said.keep(&mut tx, asked.id, (kind, holder)).await?;
        opens_as_answered(&mut tx, &asked.subject()).await?;
        let record = self.mark_record(EventActionCode::Update, ehr_id, None, REGISTER);
        self.commit_act_recorded(tx, vec![record]).await?;
        drop(conn);
        tracing::info!("a person answered whose a record in doubt is");
        self.settle_records_in_doubt().await?;
        self.record_in_doubt(ehr_id).await
    }

    /// Takes back what [`Self::answer_record_in_doubt`] said of the record `ehr_id`: it is
    /// in doubt again, for each patient it can be of, and closed for new documents.
    ///
    /// It opens for nobody from this transaction on, whether the Registry answers or not.
    /// What of it waits for an administrator is listed no more, since an approval would open
    /// nothing. The patient the answer named is read back before anybody else, and the message this
    /// makes about them takes the pseudonym from their `PERSON`.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for an empty or overlong reason or decider, or outside a
    /// request naming its operator, [`ServiceError::NotFound`] for no such record, and
    /// [`ServiceError::Conflict`] when no answer given here stands.
    pub async fn withdraw_answer_in_doubt(
        &self,
        ehr_id: EhrId,
        why: (&str, &str),
    ) -> Result<SortedRecord, ServiceError> {
        let said = Said::by(why)?;
        let asked = self.question_about(ehr_id).await?;
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        sqlx::query(
            "DELETE FROM pmir_waiting w USING pmir_question q \
              WHERE q.id = $1 AND q.answer = 'given' AND w.pix_id = q.holder_pix \
                AND w.namespace = q.namespace AND lower(w.value) = lower(q.value)",
        )
        .bind(asked.id)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        let withdrawn = sqlx::query(
            "UPDATE pmir_question SET state = 'open', holder_pix = NULL, without = patients, \
               since = now(), answer = 'withdrawn', emptied = false \
             WHERE id = $1 AND answer = 'given'",
        )
        .bind(asked.id)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        if withdrawn.rows_affected() == 0 {
            return Err(ServiceError::conflict(format!(
                "no answer given here stands for EHR {ehr_id}: what the index said is changed there"
            )));
        }
        said.keep(&mut tx, asked.id, (Decision::Withdraw, None))
            .await?;
        opens_as_answered(&mut tx, &asked.subject()).await?;
        let record = self.mark_record(EventActionCode::Update, ehr_id, None, REGISTER);
        self.commit_act_recorded(tx, vec![record]).await?;
        drop(conn);
        tracing::info!("a person took back the answer whose a record in doubt is");
        self.settle_records_in_doubt().await?;
        self.record_in_doubt(ehr_id).await
    }

    /// Reads back from `registry` each patient whose `PERSON` does not agree yet with what
    /// a person answered here, whatever else is being read back; how many it asked about.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer; the next look
    /// asks again.
    pub async fn pmir_read_answered(
        &self,
        registry: &Subscription,
    ) -> Result<usize, ReadBackError> {
        let waiting: Vec<String> = {
            let mut conn = acquire(&self.demographic_pool)
                .await
                .map_err(ServiceError::from)?;
            sqlx::query_scalar(concat!(
                "SELECT DISTINCT i.pix_id FROM pmir_question q \
                   CROSS JOIN LATERAL unnest(q.patients) p (pix) \
                   JOIN pmir_identity i ON i.pix_id = p.pix AND i.person_id IS NOT NULL ",
                disagrees!(),
                " AND NOT EXISTS (SELECT FROM pmir_message m WHERE m.state = 'received' \
                     AND m.identities && ARRAY[i.pix_id]) \
                  ORDER BY i.pix_id"
            ))
            .fetch_all(&mut *conn)
            .await?
        };
        for patient in &waiting {
            let mut conn = self
                .recorded_conn(&self.demographic_pool)
                .await
                .map_err(ServiceError::from)?;
            let mut tx = conn.begin().await?;
            if self.make_up(&mut tx, registry, patient).await?.answered() == Some(true) {
                self.commit_act_recorded(tx, Vec::new()).await?;
            }
        }
        Ok(waiting.len())
    }
}

/// Has each replica read again for whom the pseudonym `subject` opens its record, and wakes
/// the applier, which reads the patients concerned back.
async fn opens_as_answered(
    tx: &mut PgConnection,
    (namespace, value): &SubjectRef,
) -> Result<(), StorageError> {
    let pseudonym = Identifier {
        system: namespace.clone(),
        value: value.clone(),
    };
    question::opens_anew(tx, &pseudonym).await?;
    sqlx::query("SELECT pg_notify($1, '')")
        .bind(CHANNEL)
        .execute(&mut *tx)
        .await?;
    Ok(())
}

/// Whether the `PERSON` of the patient `pix` does not agree yet with what a person answered
/// here: it lacks a pseudonym that is theirs, or declares one that is not.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(in crate::service::demographic::identity_feed) async fn waits_for(
    conn: &mut PgConnection,
    pix: &str,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT EXISTS (SELECT 1 FROM pmir_question q \
            JOIN pmir_identity i ON i.pix_id = $1 AND i.person_id IS NOT NULL ",
        disagrees!(),
        " AND (q.holder_pix = $1 OR q.patients @> ARRAY[$1]))"
    ))
    .bind(pix)
    .fetch_one(&mut *conn)
    .await?)
}
