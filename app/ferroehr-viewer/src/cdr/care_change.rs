// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One stored care relationship at the CDR: its versions, the next version
//! of it and its removal.
//!
//! The CDR's extension `PUT {extensions}care_relationship/{uid}` commits the
//! next version and `DELETE` there removes one written in error, each with
//! `If-Match` naming the version it replaces (draft access control package,
//! ITS-REST Resources, Care Relationships). The versions are read at
//! `versioned_care_relationship/{uid}/revision_history`.

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential, decode};

impl Cdr {
    /// Reads the versions of the care relationship `uid`
    /// (`GET {extensions}versioned_care_relationship/{uid}/revision_history`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn care_relationship_history(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<RevisionHistory, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/versioned_care_relationship/{uid}/revision_history"),
        );
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Commits `relationship` as the version of the care relationship `uid`
    /// after `replaces` (`PUT {extensions}care_relationship/{uid}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`: the `412` of a
    /// version that is no longer the latest, the `403` of a caller who may
    /// not write it and the `422` of a role or period the access policy
    /// refuses among them, and the errors of the call.
    pub async fn change_care_relationship(
        &self,
        credential: &Credential,
        uid: Uuid,
        replaces: &str,
        relationship: &PartyRelationship,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::PUT, format!("/care_relationship/{uid}"));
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
        let mut request = Request::new(Method::DELETE, format!("/care_relationship/{uid}"));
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
