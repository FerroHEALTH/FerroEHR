// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Demographic (ehr-less) CONTRIBUTION — commit + retrieval, per the
//! Demographic API of ITS-REST Release-1.1.0 (DEVELOPMENT lifecycle within
//! the released spec). A demographic
//! CONTRIBUTION wraps a change-set of party / relationship versions with
//! `ehr_id = None`, committed through the shared CONTRIBUTION engine
//! ([`crate::service::contribution::commit_version_set`]) with `party_only = true`
//! (RM common master06 §Contributions).
//!
//! The retrieval reads go through `crate::storage::version_repo` (storage owns
//! the SQL — no openEHR spec governs the storage read, our own design):
//! `crate::versioning::contribution::get_contribution` is EHR-scoped and cannot serve an ehr-less
//! contribution, so the demographic chapter reads the audit + version refs here.
//! The version-refs helper unions the versions a `666|attestation|` item
//! attested (RM common master06 §Contributions — an attestation affects an
//! existing version), so the list is the full change-set, not the narrower
//! committed-only rows.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the commit interior carries the canonical \
              fragment the seam produced once; stored-content serving"
)]

use openehr_its::rest::generated::demographic::NewContribution;
use serde_json::Value;
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::service::FerroEhrService;
use crate::service::contribution::commit_version_set;
use crate::service::ehr::scope::Unscoped;
use crate::service::response::{ResourceMeta, ServiceResponse};
use crate::storage::version_repo;
use crate::versioning::contribution::served::{self, Namespace};
use crate::versioning::envelope::{self, ContributionText, Parts};
use crate::versioning::object_version_id::TreeId;

impl FerroEhrService {
    /// Commit a demographic CONTRIBUTION (ehr-less): its versions must reference
    /// party / relationship objects (an EHR-kind type inside is rejected `422`
    /// by the engine's scope check). Returns the CONTRIBUTION as
    /// [`Self::demographic_contribution`] serves it, built from what the commit
    /// wrote or, where that cannot tell what the read serves, read back, with
    /// its `ETag`/`Location` (the contribution uid).
    pub(super) async fn create_demographic_contribution(
        &self,
        body: &ContributionText,
    ) -> Result<ServiceResponse, ServiceError> {
        let Parts {
            uid,
            versions,
            audit,
        } = envelope::read::<NewContribution<Box<RawValue>>, NewContribution<Value>>(body)?;
        let answer =
            commit_version_set(self, None, uid.as_ref(), versions, &audit, true, &Unscoped).await;
        if let Err(refused) = &answer {
            crate::party_binding::joined::note_refused(&self.demographic_pool, refused).await;
        }
        let (committed, audit) = answer?;
        let body = async {
            match served::written_contribution(None, &committed, &audit)? {
                Some(written) => Ok(written),
                None => self.demographic_contribution(committed.id).await,
            }
        };
        let meta = ResourceMeta::new(String::new(), committed.id.to_string())
            .with_last_modified(committed.time_committed);
        Ok(ServiceResponse::stored(meta, body).await)
    }

    /// Retrieve a demographic (ehr-less) CONTRIBUTION by id. An EHR-scoped
    /// contribution uid here is `404` (the demographic surface only sees
    /// `ehr_id IS NULL` contributions).
    pub(super) async fn demographic_contribution(
        &self,
        contribution_id: Uuid,
    ) -> Result<Value, ServiceError> {
        let audit = version_repo::contribution::contribution_audit(
            &self.demographic_pool,
            contribution_id,
            None,
        )
        .await?
        .ok_or_else(|| {
            ServiceError::not_found(
                Missing::Contribution,
                format!("demographic CONTRIBUTION {contribution_id}"),
            )
        })?;

        // The refs helper also unions the versions this contribution's
        // `666|attestation|` items attested (RM common master06 §Contributions —
        // an attestation affects an existing version), i.e. the full change-set
        // the CONTRIBUTION covers, not just the committed rows.
        let version_refs = version_repo::contribution::contribution_version_refs(
            &self.demographic_pool,
            contribution_id,
            crate::system_log::access_context::access_delay_enforced(),
        )
        .await?;
        let mut versions: Vec<Value> = Vec::with_capacity(version_refs.len());
        for (vo_id, (t, b, v), creating_system_id, kind) in version_refs {
            versions.push(served::version_ref(
                Namespace::Demographic,
                kind,
                vo_id,
                &creating_system_id,
                TreeId::from_columns(t, b, v),
            )?);
        }
        Ok(served::envelope(
            contribution_id,
            &served::stored_audit(audit)?,
            &versions,
        ))
    }
}
