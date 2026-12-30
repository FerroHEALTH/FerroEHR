// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's `EHR_ACCESS`: the current settings and their revision history.
//!
//! ITS-REST 1.1.0 publishes no `EHR_ACCESS` operation, so these are the
//! CDR's extension routes, shaped on the `EHR_STATUS` ones:
//! `GET {extensions}ehr/{ehr_id}/ehr_access` answers the current
//! `EHR_ACCESS`, whose `settings` carry the draft access control package's
//! `ACCESS_DIRECTIVE_SETTINGS`, and
//! `.../versioned_ehr_access/revision_history` its `REVISION_HISTORY`. A
//! contribution commits the next version ([`Cdr::replace_ehr_access`]).

use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use openehr_its::rest::generated::ehr::NewContribution;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use uuid::Uuid;

use crate::cdr::contribute::sent_again;
use crate::cdr::{Cdr, CdrError, Credential, decode};

impl Cdr {
    /// Reads the current `EHR_ACCESS` of the EHR `ehr_id`
    /// (`GET {extensions}ehr/{ehr_id}/ehr_access`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn ehr_access(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<EhrAccess, CdrError> {
        let request = Request::new(Method::GET, format!("/ehr/{ehr_id}/ehr_access"));
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the revision history of the `EHR_ACCESS` of the EHR `ehr_id`
    /// (`GET {extensions}ehr/{ehr_id}/versioned_ehr_access/revision_history`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn ehr_access_history(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<RevisionHistory, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/ehr/{ehr_id}/versioned_ehr_access/revision_history"),
        );
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Commits `next`, the version of the `EHR_ACCESS` of the EHR `ehr_id`
    /// after the one it names.
    ///
    /// # Errors
    /// Those of [`Cdr::commit_contribution`].
    pub async fn replace_ehr_access(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        next: &NewContribution<EhrAccess>,
    ) -> Result<(), CdrError> {
        sent_again(|| self.commit_contribution(credential, ehr_id, next)).await
    }
}
