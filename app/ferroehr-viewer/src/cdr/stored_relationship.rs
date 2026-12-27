// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One relationship the CDR stores on its own: its versions, which a care
//! relationship keeps once it is deleted, and the next version of a membership.
//!
//! The versions are read at
//! `{ext}demographic/versioned_party_relationship/{uid}`, and `PUT` of
//! `{ext}demographic/party_relationship/{uid}` commits the next one with
//! `If-Match` naming the one it replaces and `openehr-version` its lifecycle
//! state. Both are the CDR's own extensions. A care relationship is written
//! as a contribution ([`Cdr::commit_care`]).

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request, path_segment};
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_term::codes::VersionLifecycleState;
use serde::de::{DeserializeOwned, IgnoredAny};
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::lifecycle::{Stored, VERSION, chosen_or_kept, version_header};
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The path of the versioned object of the relationship `uid`.
fn versioned(uid: Uuid) -> String {
    format!("/demographic/versioned_party_relationship/{uid}")
}

impl Cdr {
    /// Reads the versions of the relationship `uid`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn relationship_history(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<RevisionHistory, CdrError> {
        let request = Request::new(Method::GET, format!("{}/revision_history", versioned(uid)));
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads what the current version of the relationship with the versions
    /// `history` holds, `None` for a deleted one.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for a history that names no version, and
    /// the errors of [`Self::relationship_version`].
    pub async fn current_relationship(
        &self,
        credential: &Credential,
        history: &RevisionHistory,
    ) -> Result<Option<PartyRelationship>, CdrError> {
        // NOTE: RM 1.2.0 common, REVISION_HISTORY.items: in most-recent-last order.
        let uid = history
            .most_recent_version()
            .and_then(|uid| uid.parse::<VersionUid>().ok())
            .ok_or(CdrError::Shape)?;
        Ok(self.relationship_version(credential, &uid).await?.content)
    }

    /// Reads the version `uid` of a relationship.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn relationship_version<T: DeserializeOwned>(
        &self,
        credential: &Credential,
        uid: &VersionUid,
    ) -> Result<Stored<T>, CdrError> {
        let path = format!("{}/version/{}", versioned(uid.object()), path_segment(uid));
        self.stored_version(credential, &self.extensions, path)
            .await
    }

    /// The state the version after `uid` keeps, `None` for a version that is
    /// inactive or abandoned: the next one has to be given a state.
    ///
    /// The access policy counts a complete and an incomplete relationship and no
    /// other, so one that is out of use never comes back by a change.
    ///
    /// # Errors
    /// Returns the errors of [`Self::relationship_version`].
    pub async fn kept_state(
        &self,
        credential: &Credential,
        uid: &VersionUid,
    ) -> Result<Option<VersionLifecycleState>, CdrError> {
        let version: Stored<IgnoredAny> = self.relationship_version(credential, uid).await?;
        Ok(chosen_or_kept(version.state, None))
    }

    /// Commits `relationship` as the version after `replaces` of a
    /// relationship, in the lifecycle state `state`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`: the `412` of a
    /// version that is no longer the latest, the `403` of a caller who may
    /// not write it and the `422` of a role or period the access policy
    /// refuses among them, and the errors of the call.
    pub async fn change_relationship(
        &self,
        credential: &Credential,
        replaces: &VersionUid,
        relationship: &PartyRelationship,
        state: VersionLifecycleState,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(
            Method::PUT,
            format!("/demographic/party_relationship/{}", replaces.object()),
        );
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .and_then(|()| request.header("Prefer", "return=minimal"))
            .and_then(|()| request.header(VERSION, &version_header(state)))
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
}
