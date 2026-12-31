// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The merges that stand and were made without a question to anybody, though a `PERSON` of
//! theirs has a sign-in or a representation by now (#8869).
//!
//! A merge waits for an administrator when it finds one ([`super::waiting`]). One an earlier
//! candidate applied did not, and neither does one whose `PERSON` was given its sign-in or
//! its representative afterwards. Each stays as it is and is listed here. No specification governs
//! it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use serde::Serialize;
use uuid::Uuid;

use super::body::SubjectRef;
use super::shown::Party;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;

/// A merge that stands, as an administrator reads it: ids, and never a number, a pseudonym
/// or a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Standing {
    /// The message that made it.
    pub message_id: String,
    /// When it was applied.
    pub applied_at: jiff::Timestamp,
    /// Who approved it; absent when nobody was asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    /// The merged patient.
    pub patient: Party,
    /// The patient whose `PERSON` holds the records by now.
    pub survivor: Party,
    /// The records it moved.
    pub ehr_ids: Vec<EhrId>,
    /// Who reaches those records by the survivor, and whom of the merged patient's they are
    /// closed to.
    pub since_the_merge: Vec<String>,
    /// What to do about a wrong one.
    pub otherwise: &'static str,
}

/// The object id prefix the reading of one is recorded under.
const OBJECT: &str = "pmir-merge";
/// The operation of reading one.
const READ: &str = "admin_pmir_merge_read";

/// A merge that stands, with whose `PERSON` holds a record subject it moved.
#[derive(sqlx::FromRow)]
struct Row {
    message_id: String,
    applied_at: jiff_sqlx::Timestamp,
    approved_by: Option<String>,
    merged_pix: String,
    merged_person: Uuid,
    holder_pix: String,
    holder_id: Uuid,
    subjects: sqlx::types::Json<Vec<SubjectRef>>,
}

/// The merges that stand where the merged `PERSON`, or the one that holds a record subject
/// it moved, has a sign-in or a representation that is live or still to begin.
const STANDING: &str = "WITH moved AS ( \
       SELECT m.message_id, m.applied_at, m.merged_pix, m.merged_person, s.holder_id, \
              jsonb_agg(jsonb_build_array(s.namespace, s.subject_id) \
                        ORDER BY s.namespace, s.subject_id) AS subjects \
         FROM pmir_merge m \
         CROSS JOIN LATERAL jsonb_array_elements(m.subjects) AS e (subject) \
         JOIN binding_record_subject s \
           ON s.namespace = e.subject ->> 0 AND s.subject_id = e.subject ->> 1 \
        WHERE m.reverted_by IS NULL AND m.merged_person IS NOT NULL \
          AND s.holder_id <> m.merged_person \
        GROUP BY m.id, s.holder_id), \
     protected AS ( \
       SELECT party_id FROM binding_identifier WHERE retired_at IS NULL \
       UNION SELECT unnest(ARRAY[representative_id, subject_id]) FROM binding_representation \
        WHERE retired_at IS NULL AND NOT isempty(validity) \
          AND (upper_inf(validity) OR upper(validity) > CURRENT_DATE)) \
     SELECT d.message_id, d.applied_at, d.merged_pix, d.merged_person, d.holder_id, d.subjects, \
            i.pix_id AS holder_pix, \
            CASE WHEN g.approves IS NOT NULL THEN g.decided_by END AS approved_by \
       FROM moved d \
       JOIN pmir_message g ON g.message_id = d.message_id \
       JOIN pmir_identity i ON i.person_id = d.holder_id AND i.merged_into IS NULL \
      WHERE d.merged_person IN (SELECT party_id FROM protected) \
         OR d.holder_id IN (SELECT party_id FROM protected) \
      ORDER BY d.applied_at, d.merged_pix, i.pix_id";

impl FerroEhrService {
    /// The merges that stand with a sign-in or a representation on a `PERSON` of theirs,
    /// oldest first, each recorded as read by the request's operator.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer or the audit trail refuses a record.
    pub(super) async fn pmir_standing_merges(&self) -> Result<Vec<Standing>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let rows: Vec<Row> = sqlx::query_as(STANDING)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?;
        let mut standing = Vec::with_capacity(rows.len());
        for row in rows {
            let patient = self
                .waiting_party(&mut conn, &row.merged_pix, row.merged_person)
                .await?;
            let survivor = self
                .waiting_party(&mut conn, &row.holder_pix, row.holder_id)
                .await?;
            self.record_party_access(
                EventActionCode::Read,
                format!("{OBJECT}:{}", row.message_id),
                Some(READ),
            )
            .await?;
            let reached = survivor
                .readers(None)
                .into_iter()
                .map(|reader| format!("{reader} reaches the records in ehr_ids."));
            let closed = patient
                .readers(Some(&survivor))
                .into_iter()
                .map(|reader| format!("{reader} does not reach the records in ehr_ids."));
            standing.push(Standing {
                since_the_merge: reached.chain(closed).collect(),
                message_id: row.message_id,
                applied_at: row.applied_at.to_jiff(),
                approved_by: row.approved_by,
                patient,
                survivor,
                ehr_ids: self.ehrs_under(&row.subjects.0).await?,
                otherwise: "When the merge is wrong, have it undone at the Registry: each record \
                            goes back to its patient and it leaves this list by itself.",
            });
        }
        Ok(standing)
    }
}
