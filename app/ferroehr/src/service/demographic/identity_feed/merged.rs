// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What stands with a sign-in or a representation on it, for an administrator to look at: the
//! merges, and every `PERSON` that declares more than one pseudonym (#8869).
//!
//! A merge or a pseudonym waits for an administrator when it finds one (`waiting`).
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
use crate::party_binding::joined::joined_holds;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;

/// A merge that stands, as an administrator reads it: ids, and never a number, a pseudonym
/// or a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Standing {
    /// What `ferroehr pmir approve` names it by.
    pub id: Uuid,
    /// The message that made it.
    pub message_id: String,
    /// When it was applied.
    pub applied_at: jiff::Timestamp,
    /// Who confirmed it; absent while nobody did, and no sign-in or representative is given on
    /// the survivor's `PERSON` until then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    /// When a sign-in or a representative was last refused for want of that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused_at: Option<jiff::Timestamp>,
    /// The merged patient; absent when their `PERSON` was erased or is another patient's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patient: Option<Party>,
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
pub(super) const MERGE: &str = "pmir-merge";
/// The operation of reading a merge.
const READ_MERGE: &str = "admin_pmir_merge_read";
/// The object id prefix the reading of a `PERSON` with several pseudonyms is recorded under.
const SEVERAL: &str = "pmir-pseudonyms";
/// The operation of reading one.
const READ_SEVERAL: &str = "admin_pmir_pseudonyms_read";

/// A merge that stands, with whose `PERSON` holds a record subject it moved.
#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    message_id: String,
    applied_at: jiff_sqlx::Timestamp,
    confirmed_by: Option<String>,
    refused_at: Option<jiff_sqlx::Timestamp>,
    merged_pix: String,
    merged_person: Option<Uuid>,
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

/// The merges that stand, each with the `PERSON` that holds a record by it, where that one or
/// the merged `PERSON` has a sign-in or a representation that is live or still to begin, or one
/// was refused because nobody confirmed the merge: those first. Only the merge `$1`, whoever
/// reaches it, when one is given.
const STANDING: &str = concat!(
    "WITH declared AS (SELECT holder_id, namespace, subject_id FROM binding_record_subject), ",
    joined_holds!(),
    ", protected AS (",
    protected!(),
    ") SELECT m.id, m.message_id, m.applied_at, m.confirmed_by, m.merged_pix, m.merged_person, \
            CASE WHEN m.confirmed_by IS NULL THEN m.refused_at END AS refused_at, \
            h.holder_id, i.pix_id AS holder_pix, \
            (SELECT COALESCE(jsonb_agg(jsonb_build_array(d.namespace, d.subject_id) \
                                       ORDER BY d.namespace, d.subject_id), '[]') \
               FROM declared d WHERE d.holder_id = h.holder_id \
                AND (m.merged_person = m.survivor_person OR EXISTS ( \
                     SELECT FROM jsonb_array_elements(m.subjects) AS e (subject) \
                      WHERE d.namespace = e.subject ->> 0 \
                        AND lower(d.subject_id) = lower(e.subject ->> 1)))) AS subjects \
       FROM holds h \
       JOIN pmir_merge m ON m.id = h.id \
       LEFT JOIN pmir_identity i ON i.person_id = h.holder_id AND i.merged_into IS NULL \
      WHERE CASE WHEN $1::uuid IS NOT NULL THEN m.id = $1 \
                 ELSE (m.confirmed_by IS NULL AND m.refused_at IS NOT NULL) \
                   OR m.merged_person IN (SELECT party_id FROM protected) \
                   OR h.holder_id IN (SELECT party_id FROM protected) END \
      ORDER BY (m.confirmed_by IS NULL AND m.refused_at IS NOT NULL) DESC, m.applied_at, \
               m.merged_pix, h.holder_id"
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

/// What to do about a merge that is wrong.
macro_rules! wrong {
    () => {
        "When it is wrong, have it undone at the Registry: each record goes back to its patient, \
         and the merge leaves this list. When the Registry cannot undo it, because it deleted the \
         survivor, take the merged patient's pseudonym off the survivor's PERSON over the \
         Demographic API and write it on the merged patient's."
    };
}

/// What to do about a merge somebody confirmed.
const WRONG: &str = concat!(
    "When the merge is right, nothing: it stays listed. ",
    wrong!()
);

/// What to do about a merge nobody confirmed.
const OPEN: &str = concat!(
    "When the merge is right, approve it with `ferroehr pmir approve` and its id: until then the \
     survivor's PERSON gets no new sign-in and no new representative. ",
    wrong!()
);

impl FerroEhrService {
    /// The merges [`STANDING`] reads, or only that of `one`, each recorded as read by the
    /// request's operator.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer or the audit trail refuses a record.
    pub(super) async fn pmir_standing_merges(
        &self,
        one: Option<Uuid>,
    ) -> Result<Vec<Standing>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let rows: Vec<Row> = sqlx::query_as(STANDING)
            .bind(one)
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?;
        let mut standing = Vec::with_capacity(rows.len());
        for row in rows {
            let patient = match row.merged_person.filter(|person| *person != row.holder_id) {
                Some(person) => Some(
                    self.waiting_party(&mut conn, Some(&row.merged_pix), person)
                        .await?,
                ),
                None => None,
            };
            let survivor = self
                .waiting_party(&mut conn, row.holder_pix.as_deref(), row.holder_id)
                .await?;
            self.record_party_access(
                EventActionCode::Read,
                format!("{MERGE}:{}", row.id),
                Some(READ_MERGE),
            )
            .await?;
            let reached = reaching(&survivor);
            let closed = patient
                .iter()
                .flat_map(|patient| patient.readers(Some(&survivor)))
                .map(|reader| format!("{reader} does not reach the records in ehr_ids."));
            standing.push(Standing {
                since_the_merge: reached.into_iter().chain(closed).collect(),
                id: row.id,
                message_id: row.message_id,
                applied_at: row.applied_at.to_jiff(),
                what_to_do: match row.confirmed_by {
                    Some(_) => WRONG,
                    None => OPEN,
                },
                approved_by: row.confirmed_by,
                refused_at: row.refused_at.map(jiff_sqlx::Timestamp::to_jiff),
                patient,
                survivor,
                ehr_ids: self.ehrs_under(&row.subjects.0).await?,
            });
        }
        Ok(standing)
    }

    /// How many merges stand that nobody confirmed.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn pmir_unconfirmed_count(&self) -> Result<u64, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pmir_merge WHERE reverted_by IS NULL AND confirmed_by IS NULL",
        )
        .fetch_one(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        u64::try_from(count)
            .map_err(|error| ServiceError::internal("counting the merges to confirm", error))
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
