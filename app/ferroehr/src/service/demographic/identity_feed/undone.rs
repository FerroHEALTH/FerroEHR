// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What was written while a merge stood that has been undone (#8332).
//!
//! While two persons are merged, a lookup of either one arrives at the
//! survivor's record, and what is written about the other goes there. FerroEHR
//! cannot know whose a document is, so undoing the merge moves none. It names
//! every document written to either record in that time, and a person decides on
//! each. What it cannot tell it says so: a review answers `cannot-tell` with why,
//! never an empty list in its place.
//!
//! The merge row in the party store is the review; the decisions stand in the
//! clinical store beside the documents, under the merge's id and no person's.
//! Which records are whose is read from the record subjects each person declared
//! when the merge was applied. PMIR leaves the Consumer's handling to its
//! capabilities (PMIR 1.6.0 §2:3.93.4.1.3): our own design.

mod elsewhere;
mod marks;
pub mod moving;
mod source;

use std::collections::BTreeMap;

use serde::Serialize;
use uuid::Uuid;

use self::moving::Barrier;
use self::source::{Source, Stated};
use super::body::SubjectRef;
use super::not_on_copy::{NotOnCopy, still_to_set};
use super::operator::{REASON_LIMIT, operator};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::error::StorageError;
use crate::storage::marked_after_move::open_on_copies;
use crate::storage::subject_ehrs::ehrs_of_subjects;
use crate::storage::undone_merge::{Decision, Wanted, WrittenVersion, leave, written};
use crate::system_log::event::EventActionCode;
use crate::versioning::object_version_id::{TreeId, object_version_id};

/// The most versions one answer names; the undecided come first, so what is
/// left out shows once those named are decided on.
pub(in crate::service::demographic::identity_feed) const VERSIONS: i64 = 500;

/// How long an open review waits before the server looks into it again.
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_mins(10);

/// The most reviews one list names, the undecided first.
const REVIEWS: i64 = 200;

/// What an access record of a decision names beside the object.
pub(in crate::service) const REGISTER: &str = "undone-merge";

/// Where a review stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// Nobody has decided on some of what was written.
    Open,
    /// Every document has a decision, or a person closed the review.
    Decided,
    /// Nothing was written to either record while the merge stood.
    NothingWritten,
    /// What was written cannot be told in full, for the reasons it gives, and
    /// nothing that is known waits for a decision.
    CannotTell,
}

/// Why a review cannot tell everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Untold {
    /// The person who was merged had no `PERSON` here, so which record is theirs
    /// is not known.
    MergedPatientUnknown,
    /// The person who survived had no `PERSON` here, so which record was written
    /// to is not known.
    SurvivingPatientUnknown,
    /// One of the records is not shown to this caller.
    RecordNotShown,
}

/// One undone merge as the list names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UndoneMerge {
    /// The merge's id.
    pub id: Uuid,
    /// The Registry's `Patient.id` of the person who was merged.
    pub merged: String,
    /// That of the person they were merged into.
    pub survivor: String,
    /// From when a lookup of the merged person may have arrived at the survivor.
    pub from: jiff::Timestamp,
    /// When the undoing was applied here.
    pub until: jiff::Timestamp,
    /// Whether a person still has to decide something; absent until the merge was
    /// looked into.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    /// How many moved documents have a mark that is still to set on their copy.
    pub not_on_copies: i64,
}

/// The undone merges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UndoneMerges {
    /// Those with something to decide first, the newest of them first.
    pub undone_merges: Vec<UndoneMerge>,
}

/// Whose record a document was written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Side {
    /// The record of the person who survived.
    Survivor,
    /// The record of the person who was merged.
    Merged,
}

/// Whom a document names as the subject its data was received for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReceivedFor {
    /// The identifier, all but its last characters masked.
    pub id: String,
    /// Its namespace or issuer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
}

/// One version of a document.
///
/// `Debug` shows the version and never who wrote it or whom it is of.
#[derive(Clone, Serialize)]
pub struct Written {
    /// Its `OBJECT_VERSION_ID`.
    pub version_uid: String,
    /// The name it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The template it was written with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template_id: Option<String>,
    /// When it was committed.
    pub committed_at: jiff::Timestamp,
    /// The `VERSION.lifecycle_state` code.
    pub lifecycle_state: String,
    /// The `AUDIT_DETAILS.change_type` code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_type: Option<String>,
    /// The `AUDIT_DETAILS.system_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_id: Option<String>,
    /// The `AUDIT_DETAILS.committer`, a `PARTY_PROXY`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committer: Option<Box<serde_json::value::RawValue>>,
    /// The system its data came from (`FEEDER_AUDIT.originating_system_audit`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub originating_system_id: Option<String>,
    /// Whom that system names as the subject of the data
    /// (`FEEDER_AUDIT_DETAILS.subject`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub received_for: Option<ReceivedFor>,
}

impl Written {
    /// The connected system that wrote it, other than this server `own`: the one its
    /// `FEEDER_AUDIT` names, or the client that committed it for no person.
    pub(in crate::service::demographic::identity_feed) fn connected_system(
        &self,
        own: &str,
    ) -> Option<String> {
        self.originating_system_id
            .clone()
            .filter(|system| system != own)
            .or_else(|| source::client(self.committer.as_ref()?.get()))
    }
}

impl std::fmt::Debug for Written {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Written")
            .field("version_uid", &self.version_uid)
            .field("committed_at", &self.committed_at)
            .field("change_type", &self.change_type)
            .finish_non_exhaustive()
    }
}

/// What a person decided on a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decided {
    /// `leave` or `move`.
    pub decision: String,
    /// Why.
    pub reason: String,
    /// The operator who decided, or carried it out.
    pub by: String,
    /// Who said whose the document is, by name and role, for a move out of a record two
    /// patients could be of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub said_by: Option<String>,
    /// When.
    pub at: jiff::Timestamp,
    /// Whether it still has to be carried out: a move that stopped half way, which
    /// the same decision takes up again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unfinished: bool,
    /// The EHR a document was moved to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_ehr_id: Option<Uuid>,
    /// The version it became there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    /// What to know of a document a connected system wrote and a person moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

impl From<Decision> for Decided {
    fn from(decision: Decision) -> Self {
        Self {
            decision: decision.kind,
            reason: decision.reason,
            by: decision.by,
            said_by: decision.said_by,
            at: decision.at.to_jiff(),
            unfinished: !decision.done,
            to_ehr_id: decision.to_ehr_id.map(|ehr_id| ehr_id.0),
            moved_to: decision.moved_to,
            warning: decision.despite.as_deref().map(moving::meets_a_deleted_one),
        }
    }
}

/// One document written while the merge stood, with its versions of that time.
#[derive(Debug, Clone, Serialize)]
pub struct Document {
    /// The versioned object.
    pub object_id: Uuid,
    /// Its kind, such as `COMPOSITION`.
    pub kind: String,
    /// The EHR it stands in.
    pub ehr_id: Uuid,
    /// Whose record that is.
    pub record_of: Side,
    /// Whether it also has a version from before that time or from after it, so a
    /// part of it may be right where it stands.
    pub mixed: bool,
    /// Whether it stands deleted now.
    pub deleted: bool,
    /// The versions, oldest first.
    pub versions: Vec<Written>,
    /// Why it cannot be moved to the other record; absent when it can.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_movable: Option<Barrier>,
    /// What a person can do about one that cannot be moved, or whose move stopped
    /// half way, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what_to_do: Option<&'static str>,
    /// Until when a professional holds it back from the patient, which a move takes along.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_from_patient_until: Option<jiff::Timestamp>,
    /// What was decided; absent until somebody does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided: Option<Decided>,
}

impl Document {
    /// Whether somebody still has to decide on it, or to finish what was decided.
    fn waits(&self) -> bool {
        self.decided
            .as_ref()
            .is_none_or(|decided| decided.unfinished)
    }
}

/// Who closed a review by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Closed {
    /// Who.
    pub by: String,
    /// Why.
    pub reason: String,
}

/// One of the two records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewedRecord {
    /// The EHR.
    pub ehr_id: Uuid,
    /// Whose record it is.
    pub record_of: Side,
    /// The AQL query of the access log that answers who read it while the merge
    /// stood.
    pub access_log: String,
}

/// One undone merge with everything written while it stood.
#[derive(Debug, Clone, Serialize)]
pub struct Review {
    /// The merge.
    #[serde(flatten)]
    pub merge: UndoneMerge,
    /// Where the review stands.
    pub state: State,
    /// Why it cannot tell everything.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cannot_tell: Vec<Untold>,
    /// Who closed a review that has no document to decide on, and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed: Option<Closed>,
    /// The documents, the undecided first.
    pub documents: Vec<Document>,
    /// Whether there are more versions than an answer names.
    pub truncated: bool,
    /// The moved documents with a mark their copies lack: set it there, or dismiss it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_on_copy: Vec<NotOnCopy>,
    /// The two records.
    pub records: Vec<ReviewedRecord>,
}

impl Review {
    /// The document `object` of this review.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when the review names no such one.
    fn document(&self, object: Uuid) -> Result<&Document, ServiceError> {
        self.documents
            .iter()
            .find(|document| document.object_id == object)
            .ok_or_else(|| {
                ServiceError::not_found(
                    Missing::VersionedObject,
                    format!("the review of {} names no document {object}", self.merge.id),
                )
            })
    }
}

/// A `pmir_merge` row a review is made of.
#[derive(Debug, sqlx::FromRow)]
struct Row {
    id: Uuid,
    merged_pix: String,
    survivor_pix: String,
    merged_person: Option<Uuid>,
    survivor_person: Option<Uuid>,
    subjects: sqlx::types::Json<Vec<SubjectRef>>,
    survivor_subjects: Option<sqlx::types::Json<Vec<SubjectRef>>>,
    stood_from: jiff_sqlx::Timestamp,
    stood_until: jiff_sqlx::Timestamp,
    review: Option<String>,
    review_closed_by: Option<String>,
    review_reason: Option<String>,
}

/// The statement that reads reviews, ending in `$tail`.
macro_rules! review_sql {
    ($tail:literal) => {
        concat!(
            "SELECT m.id, m.merged_pix, m.survivor_pix, m.merged_person, \
     m.survivor_person, m.subjects, m.survivor_subjects, \
     COALESCE(m.stood_from, merging.received_at) AS stood_from, \
     COALESCE(undoing.settled_at, undoing.received_at) AS stood_until, \
     m.review, m.review_closed_by, m.review_reason \
     FROM pmir_merge m \
     JOIN pmir_message merging ON merging.message_id = m.message_id \
     JOIN pmir_message undoing ON undoing.message_id = m.reverted_by ",
            $tail
        )
    };
}

impl Row {
    fn merge(&self, not_on_copies: i64) -> UndoneMerge {
        UndoneMerge {
            id: self.id,
            merged: self.merged_pix.clone(),
            survivor: self.survivor_pix.clone(),
            from: self.stood_from.to_jiff(),
            until: self.stood_until.to_jiff(),
            review: self.review.clone(),
            not_on_copies,
        }
    }
}

/// The records of a review, whose each is, and why it cannot tell everything.
type Records = (BTreeMap<EhrId, Side>, Vec<Untold>);

impl FerroEhrService {
    /// The undone merges, those with something to decide first.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub async fn undone_merges(&self) -> Result<UndoneMerges, ServiceError> {
        let open = open_on_copies(&self.pool).await?;
        let waiting: Vec<Uuid> = open.keys().copied().collect();
        let mut conn = acquire(&self.demographic_pool).await?;
        let rows: Vec<Row> = sqlx::query_as(review_sql!(
            "ORDER BY m.review IS NOT DISTINCT FROM 'closed' AND m.id <> ALL ($2), \
                      stood_until DESC, m.id LIMIT $1"
        ))
        .bind(REVIEWS)
        .bind(waiting)
        .fetch_all(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        Ok(UndoneMerges {
            undone_merges: rows
                .iter()
                .map(|row| row.merge(open.get(&row.id).copied().unwrap_or_default()))
                .collect(),
        })
    }

    /// The undone merge `id` with what was written while it stood, of the records
    /// the running request may read.
    /// Each record it names something of is recorded as read.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] for no such undone merge, and [`ServiceError`]
    /// when a store does not answer.
    pub async fn undone_merge(&self, id: Uuid) -> Result<Review, ServiceError> {
        let review = self.review_of(id).await?;
        for record in &review.records {
            self.emit_mark_access(EventActionCode::Read, EhrId(record.ehr_id), None, REGISTER)
                .await?;
        }
        Ok(review)
    }

    /// The undone merge `id` as [`Self::undone_merge`] answers it, for a decision that
    /// records its own access.
    async fn review_of(&self, id: Uuid) -> Result<Review, ServiceError> {
        let row: Option<Row> = {
            let mut conn = acquire(&self.demographic_pool).await?;
            sqlx::query_as(review_sql!("WHERE m.id = $1"))
                .bind(id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(StorageError::from)?
        };
        let row = row.ok_or_else(|| {
            ServiceError::not_found(Missing::VersionedObject, format!("no undone merge {id}"))
        })?;
        let mut review = self.reviewed(row).await?;
        self.bar_another_release(&mut review.documents).await?;
        Ok(review)
    }

    /// Leaves the documents `objects` of the undone merge `id` where they stand,
    /// for `reason`. With none it closes a review that has no document to decide
    /// on, such as one that cannot tell.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for an empty or overlong reason or outside a
    /// request naming its operator, [`ServiceError::NotFound`] for no such merge
    /// or for an object the review does not name, [`ServiceError::Conflict`] for
    /// one decided on before or a review that still has documents to decide on,
    /// and [`ServiceError`] when a store does not answer.
    pub async fn undone_merge_leave(
        &self,
        id: Uuid,
        objects: &[Uuid],
        reason: &str,
    ) -> Result<Review, ServiceError> {
        let operator = operator()?;
        let reason = reasoned(reason)?;
        let review = self.review_of(id).await?;
        if objects.is_empty() {
            if review.state == State::Open {
                return Err(ServiceError::conflict(
                    "the review names documents nobody has decided on: name the ones to leave in \
                     `objects`"
                        .to_owned(),
                ));
            }
            self.close_review(id, &operator, reason).await?;
        } else {
            self.leave_documents(&review, objects, (&operator, reason))
                .await?;
        }
        let review = self.review_of(id).await?;
        self.keep_review(&review).await?;
        self.undone_merge(id).await
    }

    /// The undone merges that wait for a person: those the message `undoing` undid,
    /// or all of them.
    async fn waiting(&self, undoing: Option<&str>) -> Result<Vec<Row>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        sqlx::query_as(review_sql!(
            "WHERE m.reverted_by IS NOT NULL AND m.review IS DISTINCT FROM 'closed' \
               AND ($1::text IS NULL OR m.reverted_by = $1)"
        ))
        .bind(undoing)
        .fetch_all(&mut *conn)
        .await
        .map_err(|error| StorageError::from(error).into())
    }

    /// Looks into the undone merges nobody has looked into, and again into the open
    /// ones every ten minutes, as the server itself, so one with nothing left to
    /// decide is closed and the others are counted; how many are open.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer.
    pub async fn undone_merges_open(&self) -> Result<u64, ServiceError> {
        let unseen: Vec<Row> = {
            let mut conn = acquire(&self.demographic_pool).await?;
            sqlx::query_as(review_sql!(
                "WHERE m.review IS NULL OR (m.review = 'open' \
                   AND m.review_seen_at < now() - make_interval(secs => $2)) \
                 ORDER BY m.review_seen_at NULLS FIRST, m.applied_at LIMIT $1"
            ))
            .bind(REVIEWS)
            .bind(LOOK_AGAIN.as_secs_f64())
            .fetch_all(&mut *conn)
            .await
            .map_err(StorageError::from)?
        };
        for row in unseen {
            self.mark_records(&row).await?;
            let review = self.reviewed(row).await?;
            self.keep_review(&review).await?;
        }
        self.settle_marks().await?;
        let mut conn = acquire(&self.demographic_pool).await?;
        let open: i64 = sqlx::query_scalar("SELECT count(*) FROM pmir_merge WHERE review = 'open'")
            .fetch_one(&mut *conn)
            .await
            .map_err(StorageError::from)?;
        let open = u64::try_from(open)
            .map_err(|error| ServiceError::internal("counting the open reviews", error))?;
        crate::telemetry::metrics::metrics()
            .pmir_undone_merges_open
            .record(open, &[]);
        Ok(open)
    }

    /// The review `row` is of.
    async fn reviewed(&self, row: Row) -> Result<Review, ServiceError> {
        let (records, cannot_tell) = self.records_of(&row).await?;
        let ehrs: Vec<EhrId> = records.keys().copied().collect();
        let mut versions = written(
            &self.pool,
            row.id,
            Wanted {
                ehrs: &ehrs,
                span: (row.stood_from, row.stood_until),
                kind: None,
                objects: None,
                limit: Some(VERSIONS.saturating_add(1)),
            },
        )
        .await?;
        let most = usize::try_from(VERSIONS).unwrap_or(usize::MAX);
        let truncated = versions.len() > most;
        versions.truncate(most);
        let mut documents = documents(versions, &records)?;
        self.note_moves(&records, &mut documents).await?;
        self.note_holds(&mut documents).await?;
        self.bar(&row.survivor_pix, &row.merged_pix, &records, &mut documents)
            .await?;
        let not_on_copy = self.not_on_copies(row.id).await?;
        let closed = row
            .review_closed_by
            .clone()
            .zip(row.review_reason.clone())
            .map(|(by, reason)| Closed { by, reason });
        let state = if documents.iter().any(Document::waits) {
            State::Open
        } else if !documents.is_empty() || closed.is_some() {
            State::Decided
        } else if cannot_tell.is_empty() {
            State::NothingWritten
        } else {
            State::CannotTell
        };
        Ok(Review {
            merge: row.merge(still_to_set(&not_on_copy)),
            state,
            cannot_tell,
            closed,
            documents,
            truncated,
            not_on_copy,
            records: records
                .into_iter()
                .map(|(ehr_id, record_of)| ReviewedRecord {
                    ehr_id: ehr_id.0,
                    record_of,
                    access_log: format!(
                        "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/ehr_id/value = '{ehr_id}' \
                         AND l/time_recorded/value >= '{}' AND l/time_recorded/value <= '{}' \
                         ORDER BY l/time_recorded/value DESC",
                        row.stood_from.to_jiff(),
                        row.stood_until.to_jiff()
                    ),
                })
                .collect(),
        })
    }

    /// The records of the two persons of `row` that the running request may read.
    async fn records_of(&self, row: &Row) -> Result<Records, ServiceError> {
        let (sides, mut untold) = self.sides_of(row).await?;
        let mut records = BTreeMap::new();
        for (ehr_id, side) in sides {
            if self.may_be_told(ehr_id).await? {
                records.insert(ehr_id, side);
            } else if !untold.contains(&Untold::RecordNotShown) {
                untold.push(Untold::RecordNotShown);
            }
        }
        untold.sort();
        Ok((records, untold))
    }

    /// The records of the two persons of `row`, by the record subjects each had
    /// when the merge was applied and by their `PERSON` itself, whoever asks.
    async fn sides_of(&self, row: &Row) -> Result<Records, ServiceError> {
        let mut records = BTreeMap::new();
        let mut untold = Vec::new();
        let stored = row.survivor_subjects.as_ref().map(|subjects| &subjects.0);
        for (person, subjects, side, unknown) in [
            (
                row.merged_person,
                Some(&row.subjects.0),
                Side::Merged,
                Untold::MergedPatientUnknown,
            ),
            (
                row.survivor_person,
                stored,
                Side::Survivor,
                Untold::SurvivingPatientUnknown,
            ),
        ] {
            let Some(person) = person else {
                untold.push(unknown);
                continue;
            };
            let current = self.subject_references(&[person]).await?;
            let own = self.grants.namespace();
            // A merge applied before its survivor's subjects were kept is read by those the
            // survivor declares now, but for the ones the merge had moved to it.
            let mut references: Vec<EhrSubject> = current
                .into_keys()
                .filter(|subject| {
                    *subject.namespace == *own
                        || (subjects.is_none()
                            && !super::body::named(
                                &row.subjects.0,
                                &(subject.namespace.clone(), subject.id.clone()),
                            ))
                })
                .collect();
            references.extend(
                subjects
                    .into_iter()
                    .flatten()
                    .map(|(namespace, id)| EhrSubject::new(namespace, id)),
            );
            for (_, ehr_id) in ehrs_of_subjects(&self.pool, &references).await? {
                records.entry(ehr_id).or_insert(side);
            }
        }
        Ok((records, untold))
    }

    /// Records that `operator` leaves `objects` of `review` for `reason`, all or
    /// none.
    async fn leave_documents(
        &self,
        review: &Review,
        objects: &[Uuid],
        (operator, reason): (&str, &str),
    ) -> Result<(), ServiceError> {
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let mut records = Vec::with_capacity(objects.len());
        for object in objects {
            let document = review.document(*object)?;
            let (ehr_id, vo_id) = (EhrId(document.ehr_id), VoId(*object));
            if !leave(
                &mut tx,
                review.merge.id,
                (ehr_id, vo_id),
                (operator, reason),
            )
            .await?
            {
                return Err(ServiceError::conflict(format!(
                    "somebody has decided on {object} already"
                )));
            }
            records.push(self.mark_record(EventActionCode::Update, ehr_id, Some(vo_id), REGISTER));
        }
        self.commit_act_recorded(tx, records).await?;
        tracing::info!(
            documents = objects.len(),
            "documents written while two patients were merged are left where they stand"
        );
        Ok(())
    }
}

/// `reason` without the space around it, when it is one.
///
/// # Errors
/// [`ServiceError::BadRequest`] for an empty or overlong one.
pub(in crate::service::demographic::identity_feed) fn reasoned(
    reason: &str,
) -> Result<&str, ServiceError> {
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > REASON_LIMIT {
        return Err(ServiceError::precondition(format!(
            "a decision needs a reason of 1 to {REASON_LIMIT} characters"
        )));
    }
    Ok(reason)
}

/// The documents `versions` are of, in the order each is first named.
///
/// # Errors
/// [`StorageError::BodyInflate`] when a stored body does not inflate.
pub(in crate::service::demographic::identity_feed) fn documents(
    versions: Vec<WrittenVersion>,
    records: &BTreeMap<EhrId, Side>,
) -> Result<Vec<Document>, StorageError> {
    let mut documents: Vec<Document> = Vec::new();
    for version in versions {
        let Some(record_of) = records.get(&version.ehr_id).copied() else {
            continue;
        };
        let (trunk, branch_number, branch_version) = version.tree;
        let tree = TreeId::from_columns(trunk, branch_number, branch_version);
        let mut stated = match &version.body {
            Some(body) => Stated::read(body.text()?),
            None => Stated::default(),
        };
        let (name, template_id) = (stated.name(), stated.template_id());
        let source = stated.source();
        let written = Written {
            version_uid: object_version_id(version.vo_id, &version.creating_system_id, tree),
            name,
            template_id,
            committed_at: version.committed_at.to_jiff(),
            lifecycle_state: version.lifecycle_state,
            change_type: version.change_type,
            system_id: version.system_id,
            committer: version
                .committer
                .and_then(|text| serde_json::value::RawValue::from_string(text).ok()),
            originating_system_id: source.as_ref().and_then(|source| source.system_id.clone()),
            received_for: source.and_then(Source::received_for),
        };
        if let Some(document) = documents
            .iter_mut()
            .find(|document| document.object_id == version.vo_id.0)
        {
            document.versions.push(written);
            continue;
        }
        documents.push(Document {
            object_id: version.vo_id.0,
            kind: version.kind,
            ehr_id: version.ehr_id.0,
            record_of,
            mixed: version.mixed,
            deleted: version.deleted,
            versions: vec![written],
            not_movable: None,
            what_to_do: None,
            held_from_patient_until: None,
            decided: version.decided.map(Decided::from),
        });
    }
    Ok(documents)
}
