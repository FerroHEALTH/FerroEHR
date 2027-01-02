// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an operator still has to do on the copy of a moved document (#8907).
//!
//! Whoever restricts or holds a document that was moved is told of the move, and can often
//! not reach the record it went to. The operator who can is shown it until the mark is on
//! the copy, or until they dismiss it with a reason. No openEHR spec governs it: our own
//! design.

use std::collections::BTreeSet;

use serde::Serialize;
use uuid::Uuid;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::storage::marked_after_move::{Dismissed, Uncovered, dismiss, uncovered};
use crate::system_log::event::EventActionCode;

/// A moved document with marks somebody set after its move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotOnCopy {
    /// The document that was moved.
    pub object_id: Uuid,
    /// The record it was moved from.
    pub ehr_id: EhrId,
    /// What is still to set on the copy: `restriction` or `retention-hold`; empty once they are
    /// dismissed.
    pub marks: Vec<String>,
    /// Until when the patient does not read the copy themself: a professional holds the document
    /// back, or did so before it was moved, and the copy got the same hold. Nothing is to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_held_until: Option<jiff::Timestamp>,
    /// The record the copy is in.
    pub copy_ehr_id: EhrId,
    /// The version the document became there.
    pub copy_version_uid: String,
    /// What somebody said the copy does not need, oldest first; absent for nothing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dismissed: Vec<Dismissed>,
}

impl From<Uncovered> for NotOnCopy {
    fn from(one: Uncovered) -> Self {
        Self {
            object_id: one.object,
            ehr_id: one.ehr_id,
            marks: one.marks,
            copy_ehr_id: one.copy_ehr_id,
            copy_version_uid: one.copy_version,
            copy_held_until: one.copy_held_until.map(jiff_sqlx::Timestamp::to_jiff),
            dismissed: one.dismissed.0,
        }
    }
}

impl FerroEhrService {
    /// What the copies of the documents moved for the merge or the question `merge` do not
    /// have.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn not_on_copies(&self, merge: Uuid) -> Result<Vec<NotOnCopy>, ServiceError> {
        let found = uncovered(&self.pool, merge).await?;
        Ok(found.into_iter().map(NotOnCopy::from).collect())
    }

    /// Dismisses `marks` for the copies of `objects`, moved for `merge`, all or none:
    /// `by` is the operator, who decided it, and why. Each is recorded under `register`.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for no document or no mark, [`ServiceError::Conflict`] for
    /// one that has other marks to set than these, and [`ServiceError`] when the store does not answer.
    pub(super) async fn dismiss_on_copies(
        &self,
        merge: Uuid,
        (objects, marks): (&[Uuid], &[String]),
        by: (&str, Option<&str>, &str),
        register: &str,
    ) -> Result<(), ServiceError> {
        if objects.is_empty() || marks.is_empty() {
            return Err(ServiceError::precondition(
                "name the documents in `objects` and, in `marks`, what their copies do not need, as \
                 it is listed"
                    .to_owned(),
            ));
        }
        let marks: BTreeSet<String> = marks.iter().cloned().collect();
        let marks: Vec<String> = marks.into_iter().collect();
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let mut records = Vec::with_capacity(objects.len());
        for object in objects.iter().copied().collect::<BTreeSet<Uuid>>() {
            let ehr_id = dismiss(&mut tx, (merge, object), &marks, by)
                .await?
                .ok_or_else(|| {
                    ServiceError::conflict(format!(
                        "{object} has other marks its copy does not have than {}: read it again",
                        marks.join(", ")
                    ))
                })?;
            records.push(self.mark_record(
                EventActionCode::Update,
                ehr_id,
                Some(VoId(object)),
                register,
            ));
        }
        self.commit_act_recorded(tx, records).await
    }
}

/// How many of `listed` have a mark that is still to set on their copy.
pub(super) fn still_to_set(listed: &[NotOnCopy]) -> i64 {
    let open = listed.iter().filter(|one| !one.marks.is_empty()).count();
    i64::try_from(open).unwrap_or(i64::MAX)
}
