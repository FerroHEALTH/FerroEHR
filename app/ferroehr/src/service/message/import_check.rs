// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The dry run of an EHR Extract import: what `import_ehr` would decide, and
//! how each composition it carries fares against its operational template,
//! with nothing written.
//!
//! The import replays each `ORIGINAL_VERSION` unmodified (RM common
//! `master06-change_control_package.adoc` §The Copy Operation) and refuses
//! none for its template (#2988), so a composition whose template this CDR does
//! not hold is stored. The dry run reports that before the import runs, and the
//! import keeps such a finding with the version (`import_beside`, #8335). The dry
//! run opens no transaction, so unlike the import it asks the terminology server
//! what a commit asks it.
//! No openEHR specification governs it: our own extension of the message group
//! (#7791).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 3): EHR-Extract/dump-load compose over \
              verbatim stored content (RM common master06 §Copying)"
)]

use serde_json::Value;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::party_binding::grants::operation::Operation;
use crate::service::FerroEhrService;
use crate::service::ehr::scope::ScopeJudge;
use crate::service::ehr::validation::{Submitted, later_than_profile};
use crate::service::message::import_containers::clone_target;
use crate::service::message::received::Received;
use crate::storage::ehr_repo;
use crate::versioning::Kind;
use crate::versioning::import::{ImportContainer, ImportVersion};
use crate::versioning::lifecycle::state;
use crate::versioning::notice::ImportNotices;
use crate::versioning::stated::stated_template;
use openehr_base::validate::InvariantViolation;

/// What an import of a whole EHR stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Imported {
    /// The EHR the clone landed under.
    pub ehr_id: EhrId,
    /// The count of what no template checked.
    pub notices: ImportNotices,
}

/// What the dry run of an import found.
#[derive(Debug)]
pub struct ImportCheck {
    /// The EHR the import would create, once the extract or the caller names it.
    pub ehr_id: Option<EhrId>,
    /// The import's own admission: `None` when it would pass, else the refusal
    /// the import would answer.
    pub refusal: Option<ServiceError>,
    /// One finding per composition version the extract carries, in extract order.
    pub compositions: Vec<CompositionCheck>,
}

/// How one composition version fares against its operational template.
#[derive(Debug)]
pub struct CompositionCheck {
    /// The version's `OBJECT_VERSION_ID`.
    pub version_uid: String,
    /// The `archetype_details.template_id` the composition names.
    pub template_id: Option<String>,
    /// The finding.
    pub outcome: CompositionOutcome,
}

/// The finding on one composition version.
#[derive(Debug)]
pub enum CompositionOutcome {
    /// It passes the validation a commit runs.
    Valid,
    /// This CDR holds no operational template of the name it gives.
    TemplateMissing,
    /// It fails the validation a commit runs, with every violation.
    Invalid(Vec<InvariantViolation>),
    /// The version carries no data (a deleted version), so nothing is checked.
    NoData,
}

impl FerroEhrService {
    /// Runs `import_ehr` of `an_extract` under `an_ehr_id` as far as its
    /// admission, and validates every composition version the extract carries
    /// against its operational template, writing nothing.
    ///
    /// A refusal of the admission is reported, never raised, so the caller
    /// sees every finding at once; the composition checks run only on an
    /// extract that parses.
    ///
    /// # Errors
    /// A storage failure, or a template that is held and cannot be built.
    pub async fn check_import(
        &self,
        an_ehr_id: Option<EhrId>,
        an_extract: impl Into<Received> + Send,
        scope: &dyn ScopeJudge,
    ) -> Result<ImportCheck, ServiceError> {
        let an_extract: Received = an_extract.into();
        let containers = match super::import::parse_import_containers(&an_extract) {
            Ok((containers, _)) => containers,
            Err(refusal) => {
                return Ok(ImportCheck {
                    ehr_id: an_ehr_id,
                    refusal: Some(refusal),
                    compositions: Vec::new(),
                });
            }
        };
        let ehr_id = clone_target(an_ehr_id, &an_extract).ok();
        let refusal = self.import_refusal(an_ehr_id, &an_extract, scope).await?;
        let compositions = self.composition_checks(&containers).await?;
        Ok(ImportCheck {
            ehr_id,
            refusal,
            compositions,
        })
    }

    /// The refusal `import_ehr` would answer before it writes, or `None`.
    ///
    /// Only a finding on the extract is reported: a malformed extract, a clash
    /// with what this CDR holds, an invalid status. A caller the import grants
    /// or `scope` do not admit is refused as the import refuses it, so the dry run tells
    /// nothing about this CDR to a caller who may not import.
    ///
    /// # Errors
    /// The import's own refusal of the caller, or a storage failure.
    async fn import_refusal(
        &self,
        an_ehr_id: Option<EhrId>,
        an_extract: &Received,
        scope: &dyn ScopeJudge,
    ) -> Result<Option<ServiceError>, ServiceError> {
        let found = self.import_admission(an_ehr_id, an_extract, scope).await;
        match found {
            Ok(()) => Ok(None),
            Err(
                finding @ (ServiceError::BadRequest(_)
                | ServiceError::NotFound(_)
                | ServiceError::Conflict(_)
                | ServiceError::Unprocessable { .. }
                | ServiceError::ValidationFailed(_)),
            ) => Ok(Some(finding)),
            Err(e) => Err(e),
        }
    }

    /// The checks `import_ehr` runs before its transaction, then those it meets
    /// inside one: each new party is one the caller may write, the target id is
    /// free and of no erased EHR, and no EHR holds the subject.
    async fn import_admission(
        &self,
        an_ehr_id: Option<EhrId>,
        an_extract: &Received,
        scope: &dyn ScopeJudge,
    ) -> Result<(), ServiceError> {
        let (containers, parties) = self
            .admitted(an_extract, Operation::ImportEhr, scope)
            .await?;
        self.check_imported_episodes(&containers, &parties, None)
            .await?;
        super::import_policy::require_ehr_status(&containers)?;
        let ehr_id = clone_target(an_ehr_id, an_extract)?;
        if !parties.is_empty() {
            let signing = self.signing_ctx();
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            let judged =
                crate::versioning::import_parties::judge_parties(&mut conn, &signing, &parties)
                    .await;
            drop(conn);
            if let Err(refused) = judged {
                let named: Vec<VoId> = parties.iter().map(|party| party.vo_id).collect();
                return Err(self.party_refused(&named, refused).await.flattened());
            }
        }
        let mut conn = crate::db::acquire::acquire(&self.pool).await?;
        if let Err(refused) = super::import_erased::free_target(&mut conn, ehr_id).await {
            drop(conn);
            return Err(self.id_refused(ehr_id, refused).await);
        }
        if let Some((subject_id, namespace)) = imported_subject(&containers)
            && ehr_repo::ehr_id_by_subject(&mut *conn, subject_id, namespace)
                .await?
                .is_some()
        {
            return Err(ServiceError::Conflict(crate::error::refusal::Refusal::new(
                crate::error::refusal::Clash::EhrForSubject,
                "another EHR in this CDR holds the subject the extract's EHR_STATUS names",
            )));
        }
        Ok(())
    }

    /// Validates every composition version of `containers` the way a commit
    /// does, against the operational template it names.
    ///
    /// # Errors
    /// A storage failure, or a held template that cannot be built.
    async fn composition_checks(
        &self,
        containers: &[ImportContainer],
    ) -> Result<Vec<CompositionCheck>, ServiceError> {
        let mut out = Vec::new();
        for container in containers.iter().filter(|c| c.kind == Kind::Composition) {
            for version in &container.versions {
                let version_uid = format!(
                    "{}::{}::{}",
                    container.vo_id, version.creating_system_id, version.tree
                );
                let template_id = stated_template(&version.data).map(str::to_owned);
                let outcome = self
                    .composition_outcome(&version.data, template_id.as_deref(), version)
                    .await?;
                out.push(CompositionCheck {
                    version_uid,
                    template_id,
                    outcome,
                });
            }
        }
        Ok(out)
    }

    /// The finding on one composition version's `data`.
    async fn composition_outcome(
        &self,
        data: &Value,
        template_id: Option<&str>,
        version: &ImportVersion,
    ) -> Result<CompositionOutcome, ServiceError> {
        if data.is_null() {
            return Ok(CompositionOutcome::NoData);
        }
        if let Some(template_id) = template_id
            && !self.registered_templates.holds(template_id).await?
        {
            return Ok(CompositionOutcome::TemplateMissing);
        }
        let incomplete = state::may_lack_values(&version.lifecycle_state);
        let checked = self
            .validate_composition_for_commit(Submitted::Canonical(data), incomplete, false)
            .await;
        match checked {
            Ok(_unchecked) => Ok(later_than_profile(self.spec_profile, data)
                .map_or(CompositionOutcome::Valid, |later| {
                    CompositionOutcome::Invalid(vec![later])
                })),
            Err(ServiceError::ValidationFailed(violations)) => {
                Ok(CompositionOutcome::Invalid(violations))
            }
            Err(ServiceError::Unprocessable { violation, .. }) => Ok(CompositionOutcome::Invalid(
                vec![InvariantViolation::here(violation.to_string())],
            )),
            Err(e) => Err(e),
        }
    }
}

/// The subject the head `EHR_STATUS` version of `containers` names, as its
/// `(id, namespace)`.
fn imported_subject(containers: &[ImportContainer]) -> Option<(&str, &str)> {
    let status = containers.iter().find(|c| c.kind == Kind::EhrStatus)?;
    let head = status.versions.last()?;
    let reference = head.data.pointer("/subject/external_ref")?;
    Some((
        reference.pointer("/id/value")?.as_str()?,
        reference.get("namespace")?.as_str()?,
    ))
}
