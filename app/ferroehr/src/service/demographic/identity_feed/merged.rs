// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What stands with a sign-in or a representation on it, for an administrator to look at: the
//! merges, and every `PERSON` that declares more than one pseudonym (#8869).
//!
//! A merge or a pseudonym waits for an administrator when it finds one ([`super::waiting`]).
//! One an earlier candidate applied did not, and neither does one whose `PERSON` was given its
//! sign-in or its representative afterwards. A pseudonym that came without a merge, or by one of
//! a patient without a `PERSON`, has no merge that lists it: the `PERSON` shows it. No
//! specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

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
    /// What an administrator can do.
    pub what_to_do: &'static str,
}

/// A `PERSON` with a sign-in or a representation that declares more than one pseudonym of one
/// domain, as an administrator reads it: ids, and never a number, a pseudonym or a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Several {
    /// The patient.
    pub patient: Party,
    /// How many pseudonyms the `PERSON` declares.
    pub pseudonyms: usize,
    /// The records under them.
    pub ehr_ids: Vec<EhrId>,
    /// Who reaches those records by the `PERSON`.
    pub reached_by: Vec<String>,
    /// What an administrator can do.
    pub what_to_do: &'static str,
}

/// The object id prefix the reading of a merge is recorded under.
const MERGE: &str = "pmir-merge";
/// The operation of reading a merge.
const READ_MERGE: &str = "admin_pmir_merge_read";
/// The object id prefix the reading of a `PERSON` with several pseudonyms is recorded under.
const SEVERAL: &str = "pmir-pseudonyms";
/// The operation of reading one.
const READ_SEVERAL: &str = "admin_pmir_pseudonyms_read";

/// A merge that stands, with whose `PERSON` holds a record subject it moved.
#[derive(sqlx::FromRow)]
struct Row {
    message_id: String,
    applied_at: jiff_sqlx::Timestamp,
    approved_by: Option<String>,
    merged_pix: String,
    merged_person: Uuid,
    holder_pix: Option<String>,
    holder_id: Uuid,
    subjects: sqlx::types::Json<Vec<SubjectRef>>,
}

/// A `PERSON` and the record subjects it declares in the domains it has several of.
#[derive(sqlx::FromRow)]
struct SeveralRow {
    holder_pix: Option<String>,
    holder_id: Uuid,
    pseudonyms: i64,
    subjects: sqlx::types::Json<Vec<SubjectRef>>,
}

/// The `PERSON`s with a sign-in or a representation that is live or still to begin, as the
/// body of a `WITH` entry.
macro_rules! protected {
    () => {
        "SELECT party_id FROM binding_identifier WHERE retired_at IS NULL \
         UNION SELECT unnest(ARRAY[representative_id, subject_id]) FROM binding_representation \
          WHERE retired_at IS NULL AND NOT isempty(validity) \
            AND (upper_inf(validity) OR upper(validity) > CURRENT_DATE)"
    };
}

/// The merges that stand where the merged `PERSON`, or the one that holds a record subject
/// it moved, has a sign-in or a representation that is live or still to begin.
const STANDING: &str = concat!(
    "WITH moved AS ( \
       SELECT m.message_id, m.applied_at, m.merged_pix, m.merged_person, s.holder_id, \
              jsonb_agg(jsonb_build_array(s.namespace, s.subject_id) \
                        ORDER BY s.namespace, s.subject_id) AS subjects \
         FROM pmir_merge m \
         CROSS JOIN LATERAL jsonb_array_elements(m.subjects) AS e (subject) \
         JOIN binding_record_subject s \
           ON s.namespace = e.subject ->> 0 \
          AND s.subject_id IN (e.subject ->> 1, lower(e.subject ->> 1), upper(e.subject ->> 1)) \
        WHERE m.reverted_by IS NULL AND m.merged_person IS NOT NULL \
          AND s.holder_id <> m.merged_person \
        GROUP BY m.id, s.holder_id), \
     protected AS (",
    protected!(),
    ") SELECT d.message_id, d.applied_at, d.merged_pix, d.merged_person, d.holder_id, d.subjects, \
            i.pix_id AS holder_pix, \
            CASE WHEN g.approves IS NOT NULL THEN g.decided_by END AS approved_by \
       FROM moved d \
       JOIN pmir_message g ON g.message_id = d.message_id \
       LEFT JOIN pmir_identity i ON i.person_id = d.holder_id AND i.merged_into IS NULL \
      WHERE d.merged_person IN (SELECT party_id FROM protected) \
         OR d.holder_id IN (SELECT party_id FROM protected) \
      ORDER BY d.applied_at, d.merged_pix, d.holder_id"
);

/// The `PERSON`s with a sign-in or a representation that is live or still to begin and more
/// than one pseudonym of one domain, whoever wrote them. The case of an id makes no second one.
const SEVERAL_DECLARED: &str = concat!(
    "WITH protected AS (",
    protected!(),
    "), several AS ( \
       SELECT s.holder_id, count(DISTINCT lower(s.subject_id)) AS pseudonyms, \
              jsonb_agg(jsonb_build_array(s.namespace, s.subject_id) ORDER BY s.subject_id) \
                AS subjects \
         FROM binding_record_subject s \
        WHERE s.holder_id IN (SELECT party_id FROM protected) \
        GROUP BY s.holder_id, s.namespace \
       HAVING count(DISTINCT lower(s.subject_id)) > 1) \
     SELECT d.holder_id, d.pseudonyms, d.subjects, i.pix_id AS holder_pix \
       FROM several d \
       LEFT JOIN pmir_identity i ON i.person_id = d.holder_id AND i.merged_into IS NULL \
      ORDER BY d.holder_id"
);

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
                .waiting_party(&mut conn, Some(&row.merged_pix), row.merged_person)
                .await?;
            let survivor = self
                .waiting_party(&mut conn, row.holder_pix.as_deref(), row.holder_id)
                .await?;
            self.record_party_access(
                EventActionCode::Read,
                format!("{MERGE}:{}", row.message_id),
                Some(READ_MERGE),
            )
            .await?;
            let reached = reaching(&survivor);
            let closed = patient
                .readers(Some(&survivor))
                .into_iter()
                .map(|reader| format!("{reader} does not reach the records in ehr_ids."));
            standing.push(Standing {
                since_the_merge: reached.into_iter().chain(closed).collect(),
                message_id: row.message_id,
                applied_at: row.applied_at.to_jiff(),
                approved_by: row.approved_by,
                patient,
                survivor,
                ehr_ids: self.ehrs_under(&row.subjects.0).await?,
                what_to_do: "When the merge is right, nothing: it stays listed. When it is wrong, \
                             have it undone at the Registry: each record goes back to its patient, \
                             and the merge leaves this list. When the Registry cannot undo it, \
                             because it deleted the survivor, take the merged patient's pseudonym \
                             off the survivor's PERSON over the Demographic API and write it on \
                             the merged patient's.",
            });
        }
        Ok(standing)
    }

    /// The `PERSON`s with a sign-in or a representation that declare more than one pseudonym of
    /// one domain, each recorded as read by the request's operator.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer or the audit trail refuses a record.
    pub(super) async fn pmir_several_pseudonyms(&self) -> Result<Vec<Several>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let rows: Vec<SeveralRow> = sqlx::query_as(SEVERAL_DECLARED)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?;
        let mut several = Vec::with_capacity(rows.len());
        for row in rows {
            let patient = self
                .waiting_party(&mut conn, row.holder_pix.as_deref(), row.holder_id)
                .await?;
            self.record_party_access(
                EventActionCode::Read,
                format!("{SEVERAL}:{}", row.holder_id),
                Some(READ_SEVERAL),
            )
            .await?;
            several.push(Several {
                reached_by: reaching(&patient),
                patient,
                pseudonyms: usize::try_from(row.pseudonyms)
                    .map_err(|error| ServiceError::internal("counting the pseudonyms", error))?,
                ehr_ids: self.ehrs_under(&row.subjects.0).await?,
                what_to_do: "When the records are all this patient's, nothing: the PERSON stays \
                             listed. When a merge in standing_merges brought a wrong one, do what \
                             that entry says. Otherwise have the pseudonym corrected at the \
                             Registry and take it off the PERSON over the Demographic API.",
            });
        }
        Ok(several)
    }
}

/// Who reaches the records of `patient`, in words.
fn reaching(patient: &Party) -> Vec<String> {
    patient
        .readers(None)
        .into_iter()
        .map(|reader| format!("{reader} reaches the records in ehr_ids."))
        .collect()
}
