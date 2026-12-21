// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One composition: a version of it with its commit audit, its revision
//! history, and its content in each format the CDR serves.
//!
//! ITS-REST 1.1.0 EHR API: `GET {api}ehr/{ehr_id}/versioned_composition/
//! {versioned_object_uid}/version/{version_uid}` answers the
//! `ORIGINAL_VERSION`, `.../revision_history` its `REVISION_HISTORY`, and
//! `GET {api}ehr/{ehr_id}/composition/{uid_based_id}` the composition in the
//! format the `Accept` header names (canonical JSON or XML, or the simplified
//! FLAT and STRUCTURED formats, ITS-REST `master02` §MIME Types).

use std::fmt;
use std::str::FromStr;

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request, path_segment};
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::composition::composition::Composition;
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential};

/// The id of one version of a composition, `{uuid}::{system}::{tree}`
/// (openEHR BASE 1.2.0, `OBJECT_VERSION_ID`), the address of a composition
/// page.
#[derive(Clone, PartialEq, Eq)]
pub struct VersionUid {
    object: Uuid,
    system: String,
    tree: String,
}

impl fmt::Debug for VersionUid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_string())
    }
}

impl fmt::Display for VersionUid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}::{}::{}", self.object, self.system, self.tree)
    }
}

/// Why a text is no version id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not an OBJECT_VERSION_ID of a versioned object uid, a system id and a version tree id")]
pub struct NotAVersionUid;

impl FromStr for VersionUid {
    type Err = NotAVersionUid;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split("::");
        let (Some(object), Some(system), Some(tree), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(NotAVersionUid);
        };
        let object = object.parse::<Uuid>().ok().ok_or(NotAVersionUid)?;
        // NOTE: openEHR BASE 1.2.0, OBJECT_VERSION_ID and VERSION_TREE_ID: a system id
        // is a domain name or an OID, and a tree id is one or three whole numbers.
        let system_ok = !system.is_empty()
            && system
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        let numbers: Vec<&str> = tree.split('.').collect();
        let tree_ok = matches!(numbers.len(), 1 | 3)
            && numbers
                .iter()
                .all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if !(system_ok && tree_ok) {
            return Err(NotAVersionUid);
        }
        Ok(Self {
            object,
            system: system.to_owned(),
            tree: tree.to_owned(),
        })
    }
}

impl VersionUid {
    /// The versioned object's uid.
    #[must_use]
    pub fn object(&self) -> Uuid {
        self.object
    }

    /// The trunk number of the version tree id.
    #[must_use]
    pub fn number(&self) -> Option<u32> {
        self.tree.split('.').next()?.parse().ok()
    }

    /// The version `number` of the same versioned object in the same system.
    #[must_use]
    pub fn with_number(&self, number: u32) -> Self {
        Self {
            object: self.object,
            system: self.system.clone(),
            tree: number.to_string(),
        }
    }
}

/// The formats a composition is read in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// Canonical JSON.
    Json,
    /// Canonical XML.
    Xml,
    /// The simplified FLAT format.
    Flat,
    /// The simplified STRUCTURED format.
    Structured,
}

impl Format {
    /// The media type the `Accept` header names (ITS-REST `master02`
    /// §MIME Types).
    #[must_use]
    pub fn media_type(self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::Xml => "application/xml",
            Self::Flat => "application/openehr.wt.flat+json",
            Self::Structured => "application/openehr.wt.structured+json",
        }
    }
}

impl Cdr {
    /// Reads the version `uid` of a composition of the EHR `ehr_id`
    /// (`GET {api}ehr/{ehr_id}/versioned_composition/{object}/version/{uid}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of a
    /// version the EHR does not hold among them, and the errors of the call.
    pub async fn composition_version(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
    ) -> Result<OriginalVersion<Composition>, CdrError> {
        let path = format!(
            "/ehr/{ehr_id}/versioned_composition/{}/version/{}",
            uid.object(),
            path_segment(uid)
        );
        self.send(Request::new(Method::GET, path), credential).await
    }

    /// Reads the revision history of the versioned composition `object` of
    /// the EHR `ehr_id`
    /// (`GET {api}ehr/{ehr_id}/versioned_composition/{object}/revision_history`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn revision_history(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        object: Uuid,
    ) -> Result<RevisionHistory, CdrError> {
        let path = format!("/ehr/{ehr_id}/versioned_composition/{object}/revision_history");
        self.send(Request::new(Method::GET, path), credential).await
    }

    /// Reads the version `uid` of a composition as the text of `format`
    /// (`GET {api}ehr/{ehr_id}/composition/{uid}` with its `Accept`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] for a body that is no UTF-8 text, and the errors
    /// of the call.
    pub async fn composition_text(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
        format: Format,
    ) -> Result<String, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!("/ehr/{ehr_id}/composition/{}", path_segment(uid)),
        );
        request
            .header("accept", format.media_type())
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await?;
        String::from_utf8(answer.body().to_vec())
            .ok()
            .ok_or(CdrError::Shape)
    }

    /// Holds the composition `hold` names from the person's own access until a
    /// professional releases it or its end passes (`POST {api}admin/access-delay`,
    /// FerroEHR's own extension of the EHDS Art. 3(3) delay).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `400` of a CDR whose access delay is off or an end past its limit, and
    /// the errors of the call.
    pub async fn hold_composition(
        &self,
        credential: &Credential,
        hold: &Hold,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::POST, String::from("/admin/access-delay"));
        request
            .json_body(hold, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.api, request, credential, StatusCode::NO_CONTENT)
            .await
            .map(drop)
    }
}

/// A hold of one composition from the person's own access, as the CDR's
/// access-delay register takes it.
#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub struct Hold {
    /// The EHR that holds the composition.
    pub ehr_id: Uuid,
    /// The composition's versioned object.
    pub vo_id: Uuid,
    /// When the hold ends, or `None` for the CDR's limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<jiff::Timestamp>,
    /// Why the composition is held.
    pub note: String,
}

impl fmt::Debug for Hold {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hold")
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::{NotAVersionUid, VersionUid};

    #[test]
    fn a_version_uid_reads_and_writes_its_three_parts() {
        let text = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::3";
        let uid: VersionUid = text.parse().expect("a version uid");
        assert_eq!(uid.to_string(), text);
        assert_eq!(uid.number(), Some(3));
        assert_eq!(
            uid.with_number(2).to_string(),
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2"
        );
    }

    #[test]
    fn a_branched_tree_reads_its_trunk() {
        let uid: VersionUid = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2.1.4"
            .parse()
            .expect("a version uid");
        assert_eq!(uid.number(), Some(2));
    }

    #[test]
    fn a_text_of_another_form_is_refused() {
        for text in [
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f",
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr",
            "not-a-uuid::example.cdr::1",
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example cdr::1",
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1.2",
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1::2",
            "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::/x::1",
        ] {
            assert_eq!(text.parse::<VersionUid>(), Err(NotAVersionUid), "{text}");
        }
    }
}
