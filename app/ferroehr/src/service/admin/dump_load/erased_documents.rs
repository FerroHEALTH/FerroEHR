// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The documents of an archived EHR whose content was erased here with the EHR each was
//! moved to (#8829, GDPR Art. 17). The record is loaded without that content, as the
//! erasure leaves it: each version is a deleted one. No openEHR spec governs the archive or
//! a physical deletion: our own design.

use std::collections::{BTreeMap, BTreeSet};

use openehr_base::validate::InvariantViolation;
use sqlx::PgConnection;

use super::prepared_load::DOCUMENT_LEFT_OUT;
use super::{DELETED_LIFECYCLE, VersionRecord};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::erasure;
use crate::storage::moved_documents::{Moved, document_emptied, empty_document};
use crate::system_log::event::{AuditEvent, EventActionCode};

/// The documents of a record whose content was erased here, with when.
pub(super) type ErasedDocuments = BTreeMap<VoId, jiff::Timestamp>;

/// Those of `rows` that are of none of the `erased` documents, each of which is of the object
/// `of` names. The others go behind them, each document's in the order it had.
pub(super) fn without<'a, T>(
    rows: &'a mut [T],
    erased: &ErasedDocuments,
    of: impl Fn(&T) -> VoId,
) -> &'a [T] {
    rows.sort_by_key(|one| erased.contains_key(&of(one)));
    let kept = rows.partition_point(|one| !erased.contains_key(&of(one)));
    rows.split_at(kept).0
}

impl FerroEhrService {
    /// Those of the documents `versions` carry a content of that was erased here.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when the register does not answer.
    pub(super) async fn erased_documents_of(
        &self,
        versions: &[VersionRecord],
    ) -> Result<ErasedDocuments, ServiceError> {
        let carried: BTreeSet<VoId> = versions
            .iter()
            .filter(|version| version.lifecycle_state != DELETED_LIFECYCLE)
            .map(|version| version.vo_id)
            .collect();
        let carried: Vec<VoId> = carried.into_iter().collect();
        let mut conn = acquire(&self.pool).await?;
        Ok(erasure::erased_documents(&mut conn, &carried).await?)
    }

    /// Empties the `erased` documents of the EHR `ehr_id`, which `tx` just loaded, and
    /// answers the access record of each. A content that is still there afterwards refuses
    /// this one record, so what is reported as left out is.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when a statement fails, and
    /// [`ServiceError::ValidationFailed`] with both ids for such a content.
    pub(super) async fn empty_erased_documents(
        &self,
        tx: &mut PgConnection,
        ehr_id: EhrId,
        erased: &ErasedDocuments,
    ) -> Result<Vec<AuditEvent>, ServiceError> {
        let mut records = Vec::with_capacity(erased.len());
        for document in erased.keys() {
            let loaded = Moved {
                ehr_id,
                vo_id: *document,
                // Every version the archive has of it goes.
                stands: true,
                stopped: true,
                restricted: false,
                is_modifiable: true,
            };
            empty_document(&mut *tx, &loaded).await?;
            if document_emptied(&mut *tx, *document).await? != Some(true) {
                return Err(ServiceError::ValidationFailed(vec![
                    InvariantViolation::at(
                        "versions",
                        format!(
                            "the content of the document {document} was erased here and could not be \
                         left out, so the EHR {ehr_id} is not loaded"
                        ),
                    ),
                ]));
            }
            let (action, document) = (EventActionCode::Create, Some(*document));
            let mut record = self.mark_record(action, ehr_id, document, DOCUMENT_LEFT_OUT);
            crate::system_log::stamp_origin(&mut record);
            records.push(record);
        }
        Ok(records)
    }
}
