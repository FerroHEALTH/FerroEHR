// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The acceptance of a typed commit body: the privacy pass over its one
//! indexed rendering, the RM and root rules of its kind over typed RM, and the
//! offload of its large media, before any connection is held (#6003).
//!
//! The rules are those of [`super::validation`] for the canonical value of the
//! same kind, with the same messages and paths. A `553|incomplete|` commit
//! keeps the canonical-JSON passes by decision (#6002). No openEHR spec governs
//! the representation a commit is validated in: our own design.

use openehr_base::prelude::ObjectVersionId;
use openehr_rm::prelude::{EhrAccess, EhrStatus, Folder};
use openehr_rm::v1_2::common::archetyped::archetyped::Archetyped;

use super::validation::{Submitted, rm_verdict};
use crate::error::{ServiceError, Violation};
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::multimedia::Images;
use crate::versioning::Kind;
use crate::versioning::body::Body;
use crate::versioning::notice::Notice;
use crate::versioning::object_version_id::components;

/// The object the version `preceding`, which an update names, is of.
pub(super) fn object_of(preceding: Option<&ObjectVersionId>) -> Option<VoId> {
    // NOTE: ITS-REST overview, Concurrency control: an id that names no version here is
    // refused where the update is judged, so here it names no object.
    preceding.and_then(|uid| Some(components(uid).ok()?.0))
}

impl FerroEhrService {
    /// Validates a commit body and, when it is valid, externalizes its large
    /// media, before any connection is held. The write goes into `ehr_id`, `None` for
    /// an EHR it creates, and `held` is the object it is a new version of.
    ///
    /// The outer error is the offload's, which refuses the write at once; the
    /// inner result is that of the content, which the caller surfaces after its
    /// own gates: a refusal, or what the commit tells of it.
    ///
    /// # Errors
    /// The offload's [`ServiceError`].
    pub(crate) async fn accept_body(
        &self,
        kind: Kind,
        (ehr_id, held): (Option<EhrId>, Option<VoId>),
        body: &mut Body,
        incomplete: bool,
    ) -> Result<Result<Vec<Notice>, ServiceError>, ServiceError> {
        let mut told = match self.validate_body(kind, body, incomplete).await {
            Ok(told) => told,
            Err(refused) => return Ok(Err(refused)),
        };
        let mut images = Images::of(ehr_id);
        match self.externalize_body(kind, held, body, &mut images).await {
            Ok(more) => told.extend(more),
            Err(refused @ ServiceError::Unprocessable { .. }) => return Ok(Err(refused)),
            Err(fault) => return Err(fault),
        }
        Ok(Ok(told))
    }

    /// The validation half of [`Self::accept_body`].
    ///
    /// # Errors
    /// As [`Self::validate_for_commit`].
    pub(crate) async fn validate_body(
        &self,
        kind: Kind,
        body: &Body,
        incomplete: bool,
    ) -> Result<Vec<Notice>, ServiceError> {
        match body {
            Body::Canonical(data) => self.validate_for_commit(kind, data, incomplete).await,
            // NOTE: a `553|incomplete|` commit keeps the canonical-JSON passes by
            // decision (#6002), so it alone takes a canonical view to validate.
            typed if incomplete => {
                let view = openehr_its::json::to_canonical_value(typed);
                self.validate_for_commit(kind, &view, true).await
            }
            typed => self.validate_typed_for_commit(kind, typed).await,
        }
    }

    /// [`Self::validate_for_commit`] over a typed body.
    ///
    /// # Errors
    /// As [`Self::validate_for_commit`].
    async fn validate_typed_for_commit(
        &self,
        kind: Kind,
        body: &Body,
    ) -> Result<Vec<Notice>, ServiceError> {
        let privacy = !kind.is_demographic() && self.privacy.applies_to(kind.as_str());
        // A COMPOSITION meets the data-minimisation pass in its RM pass's walk.
        if privacy
            && !matches!(body, Body::Composition(_))
            && let Some(rm) = body.as_rm()
        {
            self.privacy
                .enforce(kind.as_str(), crate::versioning::tree::Typed::Object(rm))?;
        }
        match body {
            Body::Composition(rm) => {
                self.validate_composition_for_commit(Submitted::Typed(rm), false, privacy)
                    .await
            }
            Body::EhrStatus(rm) => validate_ehr_status(rm).map(|()| Vec::new()),
            Body::EhrAccess(rm) => self.validate_ehr_access(rm).await.map(|()| Vec::new()),
            Body::Folder(rm) => validate_folder(rm).map(|()| Vec::new()),
            other => {
                let view = openehr_its::json::to_canonical_value(other);
                self.validate_for_commit(kind, &view, false).await
            }
        }
    }

    /// The typed twin of
    /// [`validate_ehr_access_for_commit`](Self::validate_ehr_access_for_commit):
    /// the root rule, the scheme of a present `settings`, the RM pass below the
    /// root (which leaves the open `settings` slot out) and the parties and
    /// codes the settings name.
    ///
    /// # Errors
    /// As the canonical twin.
    async fn validate_ehr_access(&self, rm: &EhrAccess) -> Result<(), ServiceError> {
        root_locatable(rm.archetype_details.as_deref(), "EHR_ACCESS")?;
        let settings = rm
            .settings
            .as_ref()
            .map(openehr_its::json::to_canonical_value);
        if let Some(settings) = &settings {
            crate::service::ehr::access_settings::check_written_settings(settings)?;
        }
        rm_verdict(openehr_sdt::rm_instance::validate_rm_and_terminology_typed(
            rm,
        ))?;
        match &settings {
            Some(settings) => {
                self.check_settings_in_force(
                    settings,
                    &crate::service::ehr::access_parties::Landing::new(),
                )
                .await
            }
            None => Ok(()),
        }
    }
}

/// The typed twin of [`super::kind_rules::validate_ehr_status`]: the root
/// rule and the RM pass (the typed value is an `EHR_STATUS` by construction).
///
/// # Errors
/// As the canonical twin.
fn validate_ehr_status(rm: &EhrStatus) -> Result<(), ServiceError> {
    root_locatable(rm.archetype_details.as_deref(), "EHR_STATUS")?;
    rm_verdict(openehr_sdt::rm_instance::validate_rm_and_terminology_typed(
        rm,
    ))
}

/// The typed twin of [`super::kind_rules::validate_folder`].
///
/// # Errors
/// As the canonical twin.
fn validate_folder(rm: &Folder) -> Result<(), ServiceError> {
    // NOTE: RM master03 §The LOCATABLE Class: `archetype_details` "is non-Void for archetype
    // root points in data", where `archetype_node_id` "carries the archetype identifier".
    if openehr_adl::hrid::is_archetype_id(&rm.archetype_node_id) && rm.archetype_details.is_none() {
        return Err(ServiceError::content_invalid(
            Violation::new(
                "is mandatory: the directory root names an archetype in archetype_node_id, \
                 so it is an archetype root and must carry ARCHETYPED",
            )
            .with_path("FOLDER.archetype_details")
            .with_invariant("LOCATABLE.Archetyped_valid"),
        ));
    }
    rm_verdict(openehr_sdt::rm_instance::validate_rm_and_terminology_typed(
        rm,
    ))
}

/// The typed twin of [`super::kind_rules::validate_root_locatable`].
///
/// # Errors
/// As the canonical twin.
fn root_locatable(details: Option<&Archetyped>, kind: &str) -> Result<(), ServiceError> {
    super::kind_rules::root_archetyped(
        kind,
        details.is_some(),
        details.is_some_and(|details| !details.archetype_id.value.is_empty()),
    )
}
