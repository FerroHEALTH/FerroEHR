// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One relationship the CDR stores on its own: its versions, the next version
//! of it, and the removal of a care relationship written in error.
//!
//! `PUT` commits the next version with `If-Match` naming the one it replaces,
//! at `{ext}care_relationship/{uid}` (draft access control package, ITS-REST
//! Resources, Care Relationships) or at
//! `{ext}demographic/party_relationship/{uid}`, both the CDR's own
//! extensions, and the versions are read at the `versioned_` resource of each.

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The resource a relationship is read and written at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resource {
    /// A care relationship, whose subject the CDR checks.
    Care,
    /// Any other relationship, a membership among them.
    Party,
}

impl Resource {
    /// The path of the relationship `uid`.
    fn one(self, uid: Uuid) -> String {
        match self {
            Self::Care => format!("/care_relationship/{uid}"),
            Self::Party => format!("/demographic/party_relationship/{uid}"),
        }
    }

    /// The path of its revision history.
    fn history(self, uid: Uuid) -> String {
        match self {
            Self::Care => format!("/versioned_care_relationship/{uid}/revision_history"),
            Self::Party => {
                format!("/demographic/versioned_party_relationship/{uid}/revision_history")
            }
        }
    }
}

impl Cdr {
    /// Reads the versions of the relationship `uid` of `resource`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn relationship_history(
        &self,
        credential: &Credential,
        resource: Resource,
        uid: Uuid,
    ) -> Result<RevisionHistory, CdrError> {
        let request = Request::new(Method::GET, resource.history(uid));
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Commits `relationship` as the version of the relationship `uid` of
    /// `resource` after `replaces`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`: the `412` of a
    /// version that is no longer the latest, the `403` of a caller who may
    /// not write it and the `422` of a role or period the access policy
    /// refuses among them, and the errors of the call.
    pub async fn change_relationship(
        &self,
        credential: &Credential,
        resource: Resource,
        uid: Uuid,
        replaces: &str,
        relationship: &PartyRelationship,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::PUT, resource.one(uid));
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .and_then(|()| request.header("Prefer", "return=minimal"))
            .and_then(|()| request.json_body(relationship, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(
            &self.extensions,
            request,
            credential,
            StatusCode::NO_CONTENT,
        )
        .await
        .map(drop)
    }

    /// Removes the care relationship `uid`, written in error, over its
    /// version `replaces` (`DELETE {extensions}care_relationship/{uid}`); its
    /// earlier versions keep it.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`: the `412` of a
    /// version that is no longer the latest and the `403` of a caller who may
    /// not write it among them, and the errors of the call.
    pub async fn remove_care_relationship(
        &self,
        credential: &Credential,
        uid: Uuid,
        replaces: &str,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::DELETE, Resource::Care.one(uid));
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(
            &self.extensions,
            request,
            credential,
            StatusCode::NO_CONTENT,
        )
        .await
        .map(drop)
    }
}
