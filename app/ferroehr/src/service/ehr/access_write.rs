// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The replacement of an EHR's `EHR_ACCESS` in one write
//! (`PUT {extensions}/ehr/{ehr_id}/ehr_access`), **our own extension**.
//!
//! ITS-REST 1.1.0 publishes no `EHR_ACCESS` write. The write is the
//! one-version CONTRIBUTION the EHR-scoped contribution path commits, so it
//! meets the same `EHR_ACCESS` writer gate (gate-keepers and the
//! controller's marking and exclusions, draft access control, Reading and
//! Writing the Settings) and the same refusals: no specification governs
//! the route, our own design.

use openehr_base::prelude::TerminologyId;
use openehr_its::rest::generated::common::{UpdateAudit, UpdateAuditData, UpdateVersion};
use openehr_rm::prelude::{CodePhrase, DvCodedText, EhrAccess, PartyProxy};

use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::service::FerroEhrService;
use crate::service::contribution::commit_version_set;
use crate::service::ehr::scope::Unscoped;
use crate::service::response::ResourceMeta;
use crate::service::version_update::WriteRequest;
use crate::versioning::audit::change_type;
use crate::versioning::coded::LIFECYCLE_STATE;
use crate::versioning::envelope::MemberData;
use crate::versioning::lifecycle::state;

/// The `openehr` coded text of `code` named `value`.
fn openehr_code(code: &str, value: &str) -> DvCodedText {
    DvCodedText {
        value: value.to_owned(),
        defining_code: CodePhrase {
            terminology_id: TerminologyId {
                value: String::from("openehr"),
            },
            code_string: code.to_owned(),
            preferred_term: None,
        },
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    }
}

impl FerroEhrService {
    /// Replaces the whole `EHR_ACCESS` of the EHR `ehr_id` with
    /// `request.data`, as the next version after `request.preceding`, and
    /// returns the committed version's [`ResourceMeta`].
    ///
    /// The audit is the one the request states, its change type
    /// `251|modification|` when it states none, and its committer the one
    /// the request carries, which the commit judges against the caller.
    ///
    /// # Errors
    /// The refusals of the contribution path: [`ServiceError::NotFound`] for
    /// an EHR the caller may not see, [`ServiceError::VersionConflict`] when
    /// `preceding` is not the current version, [`ServiceError::Forbidden`]
    /// for a caller who is no gate-keeper or who changes the controller's
    /// marking, [`ServiceError::Unprocessable`] for settings that break the
    /// model, and the storage errors of the commit.
    pub async fn replace_ehr_access(
        &self,
        ehr_id: EhrId,
        request: WriteRequest<EhrAccess>,
        committer: PartyProxy,
    ) -> Result<ResourceMeta, ServiceError> {
        let mut audit = request.audit.unwrap_or_else(|| {
            UpdateAudit::UpdateAudit(UpdateAuditData {
                _type: None,
                system_id: None,
                change_type: openehr_code("", ""),
                description: None,
                committer,
                additional_properties: std::collections::BTreeMap::new(),
            })
        });
        let UpdateAudit::UpdateAudit(data) = &mut audit else {
            return Err(ServiceError::exception(
                "an EHR_ACCESS write reached its commit with an attestation for its audit",
            ));
        };
        if data.change_type.defining_code.code_string.is_empty() {
            data.change_type = openehr_code(change_type::MODIFICATION, "modification");
        }
        let lifecycle = LIFECYCLE_STATE.served(
            request
                .lifecycle_state
                .as_deref()
                .unwrap_or(state::COMPLETE),
            request.lifecycle_text.as_deref(),
        );
        let body = serde_json::to_value(&request.data)
            .map_err(|e| ServiceError::internal("render an EHR_ACCESS body", e))?;
        let version = UpdateVersion {
            preceding_version_uid: request.preceding,
            signature: request.signature,
            lifecycle_state: lifecycle,
            attestations: None,
            data: Some(MemberData::Value(body)),
            commit_audit: audit.clone(),
            additional_properties: std::collections::BTreeMap::new(),
        };
        let (landed, _) = commit_version_set(
            self,
            Some(ehr_id),
            None,
            vec![version],
            &audit,
            false,
            &Unscoped,
        )
        .await?;
        let written = landed
            .versions
            .first()
            .ok_or_else(|| ServiceError::exception("an EHR_ACCESS write committed no version"))?;
        Ok(ResourceMeta::new(ehr_id.to_string(), written.version_uid())
            .with_last_modified(written.time_committed))
    }
}
