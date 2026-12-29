// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's contributions: which ones committed a version of the record in
//! a window, the versions one of them commits, and the names of the
//! compositions among those versions.
//!
//! The contributions and the names are two AQL queries over the record's
//! versions; one contribution is ITS-REST 1.1.0's
//! `GET {api}ehr/{ehr_id}/contribution/{uid}`.

use std::collections::BTreeMap;

use http::Method;
use openehr_its::rest::client::{Request, path_segment};
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// The name of each composition version committed since `$from`, by its
/// version id, the superseded ones and those on a branch among them.
// NOTE: AQL 1.1, "Version predicate": `VERSION v` alone is the latest version of each object.
pub const NAMES_SINCE: &str = "SELECT v/uid/value, c/name/value \
     FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c \
     WHERE e/ehr_id/value = $ehr_id AND v/commit_audit/time_committed/value >= $from";

/// Each version committed since `$from`, newest first, by the contribution
/// that committed it, with its commit audit. The limit is one
/// row past what a page reads, which says that there are more.
pub const COMMITTED_SINCE: &str = "SELECT v/contribution/id/value, v/commit_audit/time_committed/value, \
     v/commit_audit/committer, v/commit_audit/change_type/value \
     FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] \
     WHERE e/ehr_id/value = $ehr_id AND v/commit_audit/time_committed/value >= $from \
     ORDER BY v/commit_audit/time_committed/value DESC LIMIT 1001";

/// The most versions one reading of [`COMMITTED_SINCE`] looks at.
const MOST_VERSIONS: usize = 1000;

/// One contribution, by the audit of the newest version it committed.
#[derive(Clone, PartialEq, Eq)]
pub struct Summary {
    /// The contribution's uid.
    pub uid: String,
    /// When it was committed, an RFC 3339 instant.
    pub time_committed: String,
    /// The committer's name.
    pub committer: Option<String>,
    /// Whether the record's own person or their representative committed it
    /// (`PARTY_SELF`, `PARTY_RELATED`).
    pub by_person: bool,
    /// The text of the change type: creation, amendment, modification, deleted.
    pub change: String,
}

impl std::fmt::Debug for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Summary")
            .field("uid", &self.uid)
            .finish_non_exhaustive()
    }
}

/// One contribution: the versions it commits and its own audit.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Committed {
    /// A reference to each version (RM 1.2.0 common, `CONTRIBUTION.versions`).
    pub versions: Vec<VersionRef>,
    /// Its audit (RM 1.2.0 common, `CONTRIBUTION.audit`).
    pub audit: Audit,
}

/// What the audit of a contribution says of the change.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Audit {
    /// The type of the change.
    pub change_type: Text,
}

/// A coded text, its value alone.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Text {
    /// The text.
    pub value: String,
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
    /// The contributions that committed a version of the record at or after
    /// `from`, newest first, and whether the CDR held more versions than the
    /// query reads ([`COMMITTED_SINCE`]).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for a refused query and
    /// [`CdrError::Shape`] for a result set of another shape.
    pub async fn contributions_since(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        from: &str,
    ) -> Result<(Vec<Summary>, bool), CdrError> {
        let parameters = BTreeMap::from([("from", from.to_owned())]);
        let set = self
            .query(
                credential,
                Scope::Record(ehr_id),
                COMMITTED_SINCE,
                &parameters,
            )
            .await?;
        let more = set.rows.len() > MOST_VERSIONS;
        let mut listed: Vec<Summary> = Vec::new();
        for row in set.rows {
            let [uid, time, committer, change] = row.as_slice() else {
                return Err(CdrError::Shape);
            };
            let uid = uid.as_str().ok_or(CdrError::Shape)?;
            if listed.iter().any(|summary| summary.uid == uid) {
                continue;
            }
            listed.push(Summary {
                uid: uid.to_owned(),
                time_committed: time.as_str().ok_or(CdrError::Shape)?.to_owned(),
                committer: committer["name"].as_str().map(str::to_owned),
                by_person: matches!(
                    committer["_type"].as_str(),
                    Some("PARTY_SELF" | "PARTY_RELATED")
                ),
                change: change.as_str().ok_or(CdrError::Shape)?.to_owned(),
            });
        }
        Ok((listed, more))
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
