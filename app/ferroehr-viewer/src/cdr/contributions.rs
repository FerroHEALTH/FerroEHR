// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's contributions: the CDR's newest-first list of them, the
//! versions one of them commits, and the names of the compositions among
//! those versions.
//!
//! The list is the CDR's own extension, `GET {extensions}ehr/{ehr_id}/contribution`
//! (ITS-REST 1.1.0 defines only the read of one contribution); one
//! contribution is ITS-REST 1.1.0's `GET {api}ehr/{ehr_id}/contribution/{uid}`,
//! and the names are one AQL query over the record's composition versions.

use std::collections::BTreeMap;

use http::Method;
use openehr_its::rest::client::{Request, path_segment};
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// The name of each composition version committed since `$from`, by its
/// version id.
pub const NAMES_SINCE: &str = "SELECT v/uid/value, c/name/value \
     FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
     WHERE e/ehr_id/value = $ehr_id AND v/commit_audit/time_committed/value >= $from";

/// The most rows the CDR answers in one page of the list.
pub const PAGE_ROWS: u16 = 100;

/// One contribution of the list, as the CDR summarises it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Summary {
    /// The contribution's uid.
    pub uid: String,
    /// When it was committed, an RFC 3339 instant.
    pub time_committed: String,
    /// The committer's name.
    pub committer: Option<String>,
    /// Whether the record's own person committed it (`PARTY_SELF`).
    pub inserted_by_person: bool,
    /// The change type's rubric: creation, amendment, modification, deleted.
    pub change_type_rubric: String,
}

impl std::fmt::Debug for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Summary")
            .field("uid", &self.uid)
            .finish_non_exhaustive()
    }
}

/// A page of the list, with the count of all the record's contributions.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SummaryPage {
    /// The contributions, newest first.
    pub rows: Vec<Summary>,
    /// Every contribution of the record.
    pub total: u64,
}

/// The versions one contribution commits.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Committed {
    /// A reference to each version (RM 1.2.0 common, `CONTRIBUTION.versions`).
    pub versions: Vec<VersionRef>,
}

/// A reference to one version: the type of its versioned object and its id.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VersionRef {
    /// The `OBJECT_REF.type`, such as `VERSIONED_COMPOSITION`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The version id.
    pub id: RefId,
}

/// The id of a reference, its value alone.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RefId {
    /// The version id, `{uuid}::{system}::{tree}`.
    pub value: String,
}

impl Cdr {
    /// Reads the page of the record's contributions at `offset`, newest
    /// first (`GET {extensions}ehr/{ehr_id}/contribution?offset=&fetch=`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of an
    /// EHR the CDR does not hold among them, and the errors of the call.
    pub async fn contribution_page(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        offset: u64,
    ) -> Result<SummaryPage, CdrError> {
        let mut request = Request::new(Method::GET, format!("/ehr/{ehr_id}/contribution"));
        request.query("offset", offset);
        request.query("fetch", PAGE_ROWS);
        super::decode(
            &self
                .answer(&self.extensions, request, credential, http::StatusCode::OK)
                .await?,
        )
    }

    /// Reads the versions the contribution `uid` commits
    /// (`GET {api}ehr/{ehr_id}/contribution/{uid}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn contribution(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &str,
    ) -> Result<Committed, CdrError> {
        self.send(
            Request::new(
                Method::GET,
                format!("/ehr/{ehr_id}/contribution/{}", path_segment(&uid)),
            ),
            credential,
        )
        .await
    }

    /// The name of each composition version of the record committed since
    /// `from`, by its version id.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for a refused query and
    /// [`CdrError::Shape`] for a result set of another shape.
    pub async fn version_names(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        from: &str,
    ) -> Result<BTreeMap<String, String>, CdrError> {
        let parameters = BTreeMap::from([("from", from.to_owned())]);
        let set = self
            .query(credential, Scope::Record(ehr_id), NAMES_SINCE, &parameters)
            .await?;
        set.rows
            .into_iter()
            .filter_map(|row| match row.as_slice() {
                [uid, name] => match (uid.as_str(), name.as_str()) {
                    (Some(uid), Some(name)) => Some(Ok((uid.to_owned(), name.to_owned()))),
                    // NOTE: RM 1.2.0 common, VERSION.data: a deleted version holds no
                    // composition, so it has no name and its row is left out.
                    _ => None,
                },
                _ => Some(Err(CdrError::Shape)),
            })
            .collect()
    }
}
