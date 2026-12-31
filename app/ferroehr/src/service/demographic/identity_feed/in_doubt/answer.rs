// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person answers whose a pseudonym is when the Registry never will (#8847).
//!
//! A Registry without the extension leaves a pseudonym out of a patient's list and says no
//! more, so the question FerroEHR concludes from that silence has nobody to answer it. The
//! answer stands until the Registry announces the pseudonym for somebody else or says a word
//! of the question itself. No openEHR spec governs it: our own design.

use sqlx::{Connection as _, PgConnection};

use super::super::operator::operator;
use super::sorting::{REGISTER, SortedRecord, decided};
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;

impl FerroEhrService {
    /// Says that the record `ehr_id` is of the patient `holder`, the Registry's
    /// `Patient.id` of one of those it can be of, or with `None` that nobody can tell.
    ///
    /// For a patient, everybody is read back from the Registry, and the message this makes
    /// about them gives their `PERSON` the pseudonym, which opens the record.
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
        (decided_by, reason): (&str, &str),
    ) -> Result<SortedRecord, ServiceError> {
        let operator = operator()?;
        let reason = decided(decided_by, reason)?;
        let asked = self.asked_about(ehr_id).await?;
        if asked.stated || asked.state != "open" || asked.held {
            return Err(ServiceError::conflict(if asked.stated {
                format!("the index asked whose EHR {ehr_id} is: a steward answers it there")
            } else if asked.held {
                format!("EHR {ehr_id} opens for a patient, so nothing is to be answered here")
            } else {
                format!("nobody asks any more whose EHR {ehr_id} is")
            }));
        }
        if let Some(holder) = holder
            && !asked.review.patients.iter().any(|one| one == holder)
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
               answered_by = $3, answered_reason = $4 \
             WHERE id = $1 AND state = 'open' AND NOT stated \
               AND ($2::text IS NULL OR EXISTS (SELECT 1 FROM pmir_identity i \
                 WHERE i.pix_id = $2 AND i.person_id IS NOT NULL AND i.merged_into IS NULL))",
        )
        .bind(asked.question)
        .bind(holder)
        .bind(&operator)
        .bind(&reason)
        .execute(&mut *tx)
        .await
        .map_err(StorageError::from)?;
        if answered.rows_affected() == 0 {
            return Err(ServiceError::conflict(format!(
                "that patient has no PERSON here, or somebody has answered whose EHR {ehr_id} is \
                 meanwhile: read it again"
            )));
        }
        if holder.is_some() {
            super::super::standing::read_again(&mut tx).await?;
        }
        let record = self.mark_record(EventActionCode::Update, ehr_id, None, REGISTER);
        self.commit_act_recorded(tx, vec![record]).await?;
        drop(conn);
        tracing::info!("a person answered whose a record in doubt is");
        self.settle_records_in_doubt().await?;
        self.record_in_doubt(ehr_id).await
    }
}

/// Whether a person said that a pseudonym is of the patient `pix`, whose `PERSON` does not
/// declare it yet.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(in crate::service::demographic::identity_feed) async fn waits_for(
    conn: &mut PgConnection,
    pix: &str,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pmir_question q \
            JOIN pmir_identity i ON i.pix_id = q.holder_pix AND i.person_id IS NOT NULL \
           WHERE q.holder_pix = $1 AND q.answered_by IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM binding_record_subject b \
                   WHERE b.holder_id = i.person_id AND b.namespace = q.namespace \
                     AND lower(b.subject_id) = lower(q.value)))",
    )
    .bind(pix)
    .fetch_one(&mut *conn)
    .await?)
}
