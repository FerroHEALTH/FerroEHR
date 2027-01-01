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
use crate::storage::marked_after_move::{Uncovered, dismiss, uncovered};
use crate::system_log::event::EventActionCode;

/// A moved document with marks somebody set after its move, which its copy does not have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotOnCopy {
    /// The document that was moved.
    pub object_id: Uuid,
    /// The record it was moved from.
    pub ehr_id: EhrId,
    /// What to set on the copy: `restriction`, `retention-hold` or `access-delay`; empty once
    /// they are dismissed.
    pub marks: Vec<String>,
    /// The record the copy is in.
    pub copy_ehr_id: EhrId,
    /// The version the document became there.
    pub copy_version_uid: String,
    /// Who dismissed the earlier ones; absent until somebody does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dismissed: Option<Dismissed>,
}

/// Who said that a copy needs no such mark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dismissed {
    /// The operator.
    pub by: String,
    /// Who decided it, by name and role, for a record two patients could be of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    /// Why; absent once an erasure took it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When.
    pub at: jiff::Timestamp,
}

impl From<Uncovered> for NotOnCopy {
    fn from(one: Uncovered) -> Self {
        let (decided_by, reason) = (one.dismissed_said_by, one.dismissed_reason);
        let dismissed = one.dismissed_by.zip(one.dismissed_at);
        Self {
            object_id: one.object,
            ehr_id: one.ehr_id,
            marks: one.marks,
            copy_ehr_id: one.copy_ehr_id,
            copy_version_uid: one.copy_version,
            dismissed: dismissed.map(|(by, at)| Dismissed {
                by,
                decided_by,
                reason,
                at: at.to_jiff(),
            }),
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

    /// Dismisses what the copies of `objects`, moved for `merge`, do not have, all or none:
    /// `by` is the operator, who decided it, and why. Each is recorded under `register`.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for no document, [`ServiceError::Conflict`] for one that
    /// has nothing to dismiss, and [`ServiceError`] when the store does not answer.
    pub(super) async fn dismiss_on_copies(
        &self,
        merge: Uuid,
        objects: &[Uuid],
        by: (&str, Option<&str>, &str),
        register: &str,
    ) -> Result<(), ServiceError> {
        if objects.is_empty() {
            return Err(ServiceError::precondition(
                "name the documents whose copies need no such mark in `objects`".to_owned(),
            ));
        }
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let mut records = Vec::with_capacity(objects.len());
        for object in objects.iter().copied().collect::<BTreeSet<Uuid>>() {
            let ehr_id = dismiss(&mut tx, (merge, object), by)
                .await?
                .ok_or_else(|| {
                    ServiceError::conflict(format!(
                        "nothing was set on {object} after its move that its copy does not have"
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
