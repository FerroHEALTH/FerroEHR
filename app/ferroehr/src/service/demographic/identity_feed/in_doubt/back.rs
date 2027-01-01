// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The records a moved document stands in again after a restore of the clinical store alone
//! (#8908).
//!
//! The replay of the journal notes each such document, and the record stays with its patient
//! and is in doubt until the document is moved again or deleted, or a person says that it
//! belongs there. Nothing here moves one. No openEHR spec governs it: our own design.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::Connection as _;
use uuid::Uuid;

use super::decision::{Decision, Said, Taken};
use super::sorting::{DoubtfulDocument, REGISTER, SortedRecord};
use super::{RecordInDoubt, ToDo};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::storage::moved_back::{self, Noted};
use crate::system_log::event::EventActionCode;

impl FerroEhrService {
    /// Each record a moved document stands in again, with those documents.
    pub(super) async fn records_with_a_document_back(
        &self,
    ) -> Result<Vec<RecordInDoubt>, ServiceError> {
        let waiting = {
            let mut conn = acquire(&self.pool).await?;
            moved_back::waiting(&mut conn).await?
        };
        let mut records: BTreeMap<EhrId, RecordInDoubt> = BTreeMap::new();
        for back in waiting {
            let since = back.since.to_jiff();
            let record = records.entry(back.ehr_id).or_insert_with(|| RecordInDoubt {
                ehr_id: back.ehr_id,
                to_do: ToDo::StandsAgain,
                since,
                patients: Vec::new(),
                stated: false,
                other_patient_restricted: false,
                documents: Vec::new(),
            });
            record.since = record.since.min(since);
            record.documents.push(back.vo_id);
        }
        Ok(records.into_values().collect())
    }

    /// Notes on each of `documents` of the record `ehr_id` since when it stands there again,
    /// adds to `decisions` what persons said of those, and answers what the record waits for
    /// because of them.
    pub(super) async fn tell_of_documents_back(
        &self,
        ehr_id: EhrId,
        documents: &mut [DoubtfulDocument],
        decisions: &mut Vec<Taken>,
    ) -> Result<Option<ToDo>, ServiceError> {
        let noted = self.came_back_into(ehr_id).await?;
        let back: BTreeMap<Uuid, jiff::Timestamp> = noted
            .iter()
            .filter(|one| one.waits)
            .map(|one| (one.vo_id, one.since.to_jiff()))
            .collect();
        for document in documents {
            document.back_since = back.get(&document.object_id).copied();
        }
        decisions.extend(noted.into_iter().filter_map(|one| {
            let said = one.dismissed?;
            Some(Taken {
                decision: Decision::Dismiss,
                decided_by: said.said_by,
                reason: said.reason,
                operator: said.operator,
                at: said.at,
                patient: None,
                object_id: Some(one.vo_id.to_string()),
                other_ehr_id: None,
            })
        }));
        decisions.sort_by_key(|one| std::cmp::Reverse(one.at));
        Ok((!back.is_empty()).then_some(ToDo::StandsAgain))
    }

    /// What is noted of the documents of `ehr_id` that came back.
    pub(super) async fn came_back_into(&self, ehr_id: EhrId) -> Result<Vec<Noted>, ServiceError> {
        let mut conn = acquire(&self.pool).await?;
        Ok(moved_back::of_record(&mut conn, ehr_id).await?)
    }

    /// Keeps that each of `objects`, documents that were moved out of the record `ehr_id` and
    /// stand in it again, belongs there. The doubt about the record ends with the last one.
    ///
    /// # Errors
    /// [`ServiceError::BadRequest`] for no document, an empty or overlong reason or decider,
    /// or outside a request naming its operator, and [`ServiceError::Conflict`] when one of
    /// them does not stand there again or was said to belong there before; none is kept then.
    pub async fn dismiss_documents_back(
        &self,
        ehr_id: EhrId,
        objects: &[Uuid],
        why: (&str, &str),
    ) -> Result<SortedRecord, ServiceError> {
        let said = Said::by(why)?;
        let objects: BTreeSet<Uuid> = objects.iter().copied().collect();
        if objects.is_empty() {
            return Err(ServiceError::precondition(
                "name the documents that belong there in `objects`".to_owned(),
            ));
        }
        let named: Vec<Uuid> = objects.iter().copied().collect();
        let mut conn = self.recorded_conn(&self.pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let by = (
            said.decided_by.as_str(),
            said.reason.as_str(),
            said.operator.as_str(),
        );
        let kept = moved_back::dismiss(&mut tx, (ehr_id, &named), by).await?;
        if let Some(other) = objects.iter().find(|object| !kept.contains(object)) {
            return Err(ServiceError::conflict(format!(
                "{other} is no document that was moved out of EHR {ehr_id} and waits there again: \
                 `ferroehr pmir list` names those"
            )));
        }
        let record = self.mark_record(EventActionCode::Update, ehr_id, None, REGISTER);
        self.commit_act_recorded(tx, vec![record]).await?;
        drop(conn);
        tracing::info!("a document that came back with a restore belongs where it stands");
        self.settle_records_in_doubt().await?;
        self.record_in_doubt(ehr_id).await
    }
}
