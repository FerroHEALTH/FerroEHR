// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's directory: the reads of its `FOLDER` tree, of an older version
//! and of its versions, and the write of a new version.
//!
//! ITS-REST 1.1.0 EHR API: `GET {api}ehr/{ehr_id}/directory` answers the
//! current `FOLDER`, `GET .../directory/{version_uid}` a version of it, and
//! `PUT .../directory` commits a new version with `If-Match` the version it
//! replaces. The versions are the CDR's extension
//! `GET {extensions}ehr/{ehr_id}/versioned_directory/revision_history`.

use std::collections::BTreeMap;

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request, path_segment};
use openehr_rm::v1_2::common::directory::folder::Folder;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_term::codes::VersionLifecycleState;
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::lifecycle::{VERSION, version_header};
use crate::cdr::query::Scope;
use crate::cdr::status::AUDIT_DETAILS;
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The latest version of each of the record's compositions with its name,
/// its template and its commit time.
pub const COMPOSITIONS: &str = "SELECT v/uid/value, c/name/value, \
     c/archetype_details/template_id/value, v/commit_audit/time_committed/value \
     FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr_id";

/// A composition as a folder's reference names it.
#[derive(Clone, PartialEq, Eq)]
pub struct Referred {
    /// The latest version's id.
    pub version: String,
    /// The composition's name.
    pub name: String,
    /// The template it was written with.
    pub template: Option<String>,
    /// When the version was committed, an ISO 8601 date and time.
    pub committed: Option<String>,
}

impl std::fmt::Debug for Referred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Referred")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl Cdr {
    /// Reads the current directory of the EHR `ehr_id`
    /// (`GET {api}ehr/{ehr_id}/directory`), `None` when the EHR has none or
    /// its latest version is a deletion.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, `204` and
    /// `404`, and the errors of the call.
    pub async fn directory(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<Folder>, CdrError> {
        let request = Request::new(Method::GET, format!("/ehr/{ehr_id}/directory"));
        // NOTE: ITS-REST 1.1.0 EHR API, directory_get_at_time: 204 is a deleted directory and 404
        // an EHR without one; an EHR the CDR does not hold is the record header's own 404.
        match self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => decode(&answer).map(Some),
            Err(error)
                if matches!(
                    error.refused(),
                    Some(StatusCode::NO_CONTENT | StatusCode::NOT_FOUND)
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Reads the version `uid` of the directory of the EHR `ehr_id`
    /// (`GET {api}ehr/{ehr_id}/directory/{version_uid}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn directory_version(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
    ) -> Result<Folder, CdrError> {
        self.send(
            Request::new(
                Method::GET,
                format!("/ehr/{ehr_id}/directory/{}", path_segment(uid)),
            ),
            credential,
        )
        .await
    }

    /// Reads the revision history of the directory of the EHR `ehr_id`
    /// (`GET {extensions}ehr/{ehr_id}/versioned_directory/revision_history`),
    /// `None` when the EHR never had one.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` and `404`, and
    /// the errors of the call.
    pub async fn directory_history(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<RevisionHistory>, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/ehr/{ehr_id}/versioned_directory/revision_history"),
        );
        match self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => decode(&answer).map(Some),
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Reads the record's compositions by the uid of their versioned object.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for a refused query and
    /// [`CdrError::Shape`] for a result set of another shape.
    pub async fn referred_compositions(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<BTreeMap<Uuid, Referred>, CdrError> {
        let none = BTreeMap::<&str, String>::new();
        let set = self
            .query(credential, Scope::Record(ehr_id), COMPOSITIONS, &none)
            .await?;
        set.rows
            .iter()
            .map(|row| {
                let [uid, name, template, committed] = row.as_slice() else {
                    return Err(CdrError::Shape);
                };
                let (Some(version), Some(name)) = (uid.as_str(), name.as_str()) else {
                    return Err(CdrError::Shape);
                };
                let object = version
                    .parse::<VersionUid>()
                    .map_err(|_unparsed| CdrError::Shape)?
                    .object();
                Ok((
                    object,
                    Referred {
                        version: version.to_owned(),
                        name: name.to_owned(),
                        template: template.as_str().map(str::to_owned),
                        committed: committed.as_str().map(str::to_owned),
                    },
                ))
            })
            .collect()
    }

    /// Commits `directory` as the new version of the directory of an EHR.
    ///
    /// It replaces the version `replaces` of the EHR `ehr_id`, in the lifecycle
    /// state `state` and with `audit` as its `openehr-audit-details`
    /// (`PUT {api}ehr/{ehr_id}/directory`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, the `412` of a
    /// version that is no longer the latest among them, and the errors of the
    /// call.
    pub async fn update_directory(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        replaces: &VersionUid,
        directory: &Folder,
        state: VersionLifecycleState,
        audit: &str,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::PUT, format!("/ehr/{ehr_id}/directory"));
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .and_then(|()| request.header("Prefer", "return=minimal"))
            .and_then(|()| request.header(VERSION, &version_header(state)))
            .and_then(|()| request.header(AUDIT_DETAILS, audit))
            .and_then(|()| request.json_body(directory, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.api, request, credential, StatusCode::NO_CONTENT)
            .await
            .map(drop)
    }
}
