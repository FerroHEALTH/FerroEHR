// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's `EHR_ACCESS`: the current settings and their revision history.
//!
//! ITS-REST 1.1.0 publishes no `EHR_ACCESS` operation, so these are the
//! CDR's extension routes, shaped on the `EHR_STATUS` ones:
//! `GET {extensions}ehr/{ehr_id}/ehr_access` answers the current
//! `EHR_ACCESS`, whose `settings` carry the draft access control package's
//! `ACCESS_DIRECTIVE_SETTINGS`,
//! `.../versioned_ehr_access/revision_history` its `REVISION_HISTORY`, and
//! `PUT {extensions}ehr/{ehr_id}/ehr_access` commits a new version with
//! `If-Match` the version it replaces.

use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use uuid::Uuid;

use crate::cdr::status::version_put;
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The header by which the CDR names the directives on a category
/// that cover no composition of the record now.
const COVERS_NOTHING: &str = "covers-nothing";

/// What the CDR says committed settings cover now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Covering {
    /// Nothing the CDR warns of.
    Data,
    /// A directive on a category covers none of the documents now.
    NoneOfACategory,
}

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

    /// Commits `access` as the new version of the `EHR_ACCESS` of the EHR
    /// `ehr_id`, replacing the version `replaces`, with `audit` as its
    /// `openehr-audit-details` (`PUT {extensions}ehr/{ehr_id}/ehr_access`, the
    /// CDR's extension shaped on the `EHR_STATUS` update), and answers what
    /// the CDR says the new settings cover.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`: the `412` of a
    /// version that is no longer the latest, the `403` of a caller who is no
    /// gate-keeper and the `422` of settings the CDR refuses among them, and
    /// the errors of the call.
    pub async fn update_ehr_access(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        replaces: &str,
        access: &EhrAccess,
        audit: &str,
    ) -> Result<Covering, CdrError> {
        let request = version_put(format!("/ehr/{ehr_id}/ehr_access"), replaces, access, audit)?;
        let answer = self
            .answer(
                &self.extensions,
                request,
                credential,
                StatusCode::NO_CONTENT,
            )
            .await?;
        Ok(match answer.header(COVERS_NOTHING) {
            Some(_) => Covering::NoneOfACategory,
            None => Covering::Data,
        })
    }
}
