// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The COMPOSITION creates and updates a caller makes: of typed RM, and of
//! what the request's door read, which a draft may lack mandatory values of
//! ([`crate::service::content`]). No openEHR spec governs how a write is
//! handed to the service: our own design.

use openehr_rm::prelude::Composition;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::content::Content;
use crate::service::version_update::WriteRequest;
use crate::versioning::Kind;
use crate::versioning::body::Body;
use crate::versioning::change::Committed;

impl FerroEhrService {
    /// Commits the first version of a COMPOSITION in `ehr_id`.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when the EHR does not exist;
    /// [`ServiceError::Conflict`] when it is not modifiable;
    /// [`ServiceError::ValidationFailed`] for content that breaks an RM,
    /// terminology or template rule; [`ServiceError::Database`] on a storage
    /// failure.
    pub async fn create_composition(
        &self,
        ehr_id: EhrId,
        request: WriteRequest<Composition>,
    ) -> Result<Committed, ServiceError> {
        self.commit_new_composition(ehr_id, request.map(Body::from))
            .await
    }

    /// [`Self::create_composition`] of the content its door read.
    ///
    /// # Errors
    /// As [`Self::create_composition`], and [`ServiceError::BadRequest`] for
    /// content that lacks a value its lifecycle state demands.
    pub async fn create_composition_content(
        &self,
        ehr_id: EhrId,
        request: WriteRequest<Content<Composition>>,
    ) -> Result<Committed, ServiceError> {
        self.commit_new_composition(
            ehr_id,
            request.into_body(Kind::Composition, self.spec_profile)?,
        )
        .await
    }

    /// Commits a new version of the COMPOSITION `vo_id` of `ehr_id`.
    ///
    /// # Errors
    /// [`ServiceError::NotFound`] when the COMPOSITION does not exist in this
    /// EHR or is deleted; [`ServiceError::VersionConflict`] when the request
    /// names another version as current; [`ServiceError::Conflict`] when the
    /// EHR is not modifiable; [`ServiceError::Unprocessable`] for a broken
    /// `VERSIONED_COMPOSITION` invariant;
    /// [`ServiceError::ValidationFailed`] and [`ServiceError::Database`] as
    /// [`Self::create_composition`].
    pub async fn update_composition(
        &self,
        ehr_id: EhrId,
        vo_id: VoId,
        request: WriteRequest<Composition>,
    ) -> Result<Committed, ServiceError> {
        self.commit_composition_update(ehr_id, vo_id, request.map(Body::from))
            .await
    }

    /// [`Self::update_composition`] of the content its door read.
    ///
    /// # Errors
    /// As [`Self::update_composition`], and [`ServiceError::BadRequest`] for
    /// content that lacks a value its lifecycle state demands.
    pub async fn update_composition_content(
        &self,
        ehr_id: EhrId,
        vo_id: VoId,
        request: WriteRequest<Content<Composition>>,
    ) -> Result<Committed, ServiceError> {
        self.commit_composition_update(
            ehr_id,
            vo_id,
            request.into_body(Kind::Composition, self.spec_profile)?,
        )
        .await
    }
}
