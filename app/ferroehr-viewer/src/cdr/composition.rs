// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One composition: a version of it with its commit audit, its revision
//! history, and its content in each format the CDR serves.
//!
//! ITS-REST 1.1.0 EHR API: `GET {api}ehr/{ehr_id}/versioned_composition/
//! {versioned_object_uid}/version/{version_uid}` answers an
//! `ORIGINAL_VERSION`, or an `IMPORTED_VERSION` for one received from another
//! system, `.../revision_history` its `REVISION_HISTORY`, and `GET
//! {api}ehr/{ehr_id}/composition/{uid_based_id}` the composition in the format
//! the `Accept` header names (canonical JSON or XML, or the simplified FLAT and
//! STRUCTURED formats, ITS-REST `master02` §MIME Types).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use http::{Method, StatusCode};
use openehr_its::rest::client::{Answer, ClientError, Request, path_segment};
use openehr_rm::v1_2::access::{AsRm as _, RmObject};
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::common::change_control::version::Version;
use openehr_rm::v1_2::common::generic::audit_details::AuditDetails;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::data_types::encapsulated::dv_multimedia::DvMultimedia;
use openehr_rm::v1_2::data_types::uri::dv_uri::DvUri;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential, decode, text};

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

    /// The version id a cell of a result set names.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for no text and for one of another form.
    pub(in crate::cdr) fn named(text: Option<&str>) -> Result<Self, CdrError> {
        text.and_then(|text| text.parse().ok())
            .ok_or(CdrError::Shape)
    }

    /// The system that made the version (BASE 1.2.0,
    /// `OBJECT_VERSION_ID.creating_system_id`).
    #[must_use]
    pub fn system(&self) -> &str {
        &self.system
    }

    /// The version tree id: the trunk number, or the trunk version, the branch
    /// and the version on it (BASE 1.2.0, `VERSION_TREE_ID`).
    #[must_use]
    pub fn tree(&self) -> &str {
        &self.tree
    }

    /// The trunk version, the branch and the version on it, `None` on the trunk.
    #[must_use]
    pub fn on_branch(&self) -> Option<(u32, u32, u32)> {
        let mut numbers = self.tree.split('.').map(|number| number.parse().ok());
        Some((numbers.next()??, numbers.next()??, numbers.next()??))
    }

    /// The tree id a version of this one follows: the one before it on its
    /// line, and for the first of a branch the trunk version it is made from.
    #[must_use]
    pub fn tree_before(&self) -> Option<String> {
        match self.on_branch() {
            Some((trunk, _, 1)) => Some(trunk.to_string()),
            Some((trunk, branch, version)) => {
                Some(format!("{trunk}.{branch}.{}", version.checked_sub(1)?))
            }
            None => self
                .number()?
                .checked_sub(1)
                .filter(|before| *before > 0)
                .map(|before| before.to_string()),
        }
    }
}

/// One version of a composition as the CDR holds it: written here, or received
/// from another system.
pub struct Held {
    /// The version as its author committed it.
    pub original: OriginalVersion<Composition>,
    /// How this CDR committed the copy it received, `None` for a version written
    /// here.
    pub imported: Option<Box<AuditDetails>>,
}

impl fmt::Debug for Held {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Held")
            .field("imported", &self.imported.is_some())
            .finish_non_exhaustive()
    }
}

impl Held {
    /// The versions this one is made from: the one before it and those merged
    /// into it (RM 1.2.0 common, `ORIGINAL_VERSION.preceding_version_uid` and
    /// `other_input_version_uids`).
    pub fn inputs(&self) -> impl Iterator<Item = VersionUid> + '_ {
        self.original
            .preceding_version_uid
            .iter()
            .chain(
                self.original
                    .other_input_version_uids
                    .iter()
                    .flat_map(|merged| merged.iter()),
            )
            .filter_map(|uid| uid.value().parse().ok())
    }
}

impl From<Version<Composition>> for Held {
    // NOTE: RM 1.2.0 common, IMPORTED_VERSION: the content, the state and the id are those of the
    // ORIGINAL_VERSION in its item, and the commit audit is its own.
    fn from(version: Version<Composition>) -> Self {
        match version {
            Version::OriginalVersion(original) => Self {
                original: *original,
                imported: None,
            },
            Version::ImportedVersion(copy) => Self {
                original: *copy.item,
                imported: Some(copy.commit_audit),
            },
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

/// The kinds of image a page draws, by their IANA media types.
const DRAWN: [&str; 4] = ["image/gif", "image/jpeg", "image/png", "image/webp"];

/// What a read of one stored image found.
pub enum StoredImage {
    /// The image, as a `data:` URL.
    Drawn(String),
    /// The CDR's object store has lost it.
    Lost,
    /// No page shows it: its kind is none a page draws, or the CDR gave its URI alone
    /// and did not say that the image is lost, as for one in another bucket.
    Unshown,
}

// NOTE: our own design, an image is clinical content, so its `Debug` leaves it out.
impl fmt::Debug for StoredImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Drawn(_) => "Drawn",
            Self::Lost => "Lost",
            Self::Unshown => "Unshown",
        })
    }
}

/// The images under the node of an expanded read.
#[derive(Default)]
struct Images {
    /// The one that was asked for, where a page draws it.
    drawn: Option<String>,
    /// The URIs of the object store that came without their bytes.
    absent: BTreeSet<String>,
}

impl Images {
    /// Puts into `self` each image under `node`; `uri` is the one that was asked for.
    fn collect(&mut self, node: &dyn RmObject, uri: &str) {
        if let Some(value) = node.as_any().downcast_ref::<DvMultimedia>()
            && let Some(DvUri::DvUri(named)) = &value.uri
        {
            let kind = value.media_type.code_string.to_ascii_lowercase();
            match &value.data {
                Some(data) if named.value == uri && DRAWN.contains(&kind.as_str()) => {
                    self.drawn = Some(format!("data:{kind};base64,{data}"));
                }
                None if named.value.starts_with("s3://") => {
                    self.absent.insert(named.value.clone());
                }
                _ => {}
            }
        }
        for (_, _, child) in node.children() {
            self.collect(child, uri);
        }
    }

    /// What this says of the image `uri` where the CDR counted `lost` images.
    ///
    /// The count names none, and it is of the CDR's own bucket. So the image is lost where
    /// its bucket, and no other, has as many absent images as the CDR counted.
    fn answer(self, uri: &str, lost: usize) -> StoredImage {
        if let Some(src) = self.drawn {
            return StoredImage::Drawn(src);
        }
        let mut absent: BTreeMap<&str, usize> = BTreeMap::new();
        for bucket in self.absent.iter().filter_map(|uri| bucket_of(uri)) {
            let counted = absent.entry(bucket).or_default();
            *counted = counted.saturating_add(1);
        }
        let mut own = absent.iter().filter(|(_, absent)| **absent == lost);
        match (own.next(), own.next()) {
            (Some((bucket, _)), None)
                if self.absent.contains(uri) && bucket_of(uri) == Some(*bucket) =>
            {
                StoredImage::Lost
            }
            _ => StoredImage::Unshown,
        }
    }
}

/// The bucket an address of an object store names.
fn bucket_of(uri: &str) -> Option<&str> {
    Some(uri.strip_prefix("s3://")?.split_once('/')?.0)
}

/// The images an expanded read counts as lost, in its `ferroehr-notices`.
fn counted_lost(answer: &Answer) -> usize {
    let told = answer.header("ferroehr-notices").unwrap_or_default();
    told.split(',')
        .find_map(|word| word.trim().strip_prefix("image-missing=")?.parse().ok())
        .unwrap_or_default()
}

/// What the CDR says of one version beside its content, as far as a page asks: the
/// images its object store did not hold when the version was stored.
#[derive(Deserialize)]
struct Notices {
    notices: Vec<Notice>,
}

/// One of the [`Notices`].
#[derive(Deserialize)]
struct Notice {
    kind: String,
    uri: Option<String>,
}

impl Cdr {
    /// Reads the image `uri` of the version `uid` of a composition, as a page can
    /// show it (`GET {api}ehr/{ehr_id}/composition/{uid}?expand_multimedia=true`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors of
    /// the call.
    pub async fn composition_image(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
        uri: &str,
    ) -> Result<StoredImage, CdrError> {
        let path = format!("/ehr/{ehr_id}/composition/{}", path_segment(uid));
        let mut request = Request::new(Method::GET, path);
        request.query("expand_multimedia", true);
        let answer = self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await?;
        let composition: Composition = decode(&answer)?;
        let mut images = Images::default();
        images.collect(composition.as_rm(), uri);
        Ok(images.answer(uri, counted_lost(&answer)))
    }

    /// Reads the URIs of the images the object store did not hold when the version
    /// `uid` was stored (`GET {extensions}ehr/{ehr_id}/composition/{uid}/notices`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors of
    /// the call.
    pub async fn missing_images(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
    ) -> Result<Vec<String>, CdrError> {
        let path = format!("/ehr/{ehr_id}/composition/{}/notices", path_segment(uid));
        let request = Request::new(Method::GET, path);
        let told: Notices = decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )?;
        Ok(told
            .notices
            .into_iter()
            .filter(|notice| notice.kind == "image-missing")
            .filter_map(|notice| notice.uri)
            .collect())
    }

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
    ) -> Result<Held, CdrError> {
        let path = format!(
            "/ehr/{ehr_id}/versioned_composition/{}/version/{}",
            uid.object(),
            path_segment(uid)
        );
        let version: Version<Composition> = self
            .send(Request::new(Method::GET, path), credential)
            .await?;
        Ok(Held::from(version))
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
        text(
            &self
                .answer(&self.api, request, credential, StatusCode::OK)
                .await?,
        )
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
        assert_eq!(uid.tree_before().as_deref(), Some("2"));
        assert_eq!(uid.on_branch(), None);
    }

    #[test]
    fn a_branched_tree_reads_its_trunk() {
        let uid: VersionUid = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2.1.4"
            .parse()
            .expect("a version uid");
        assert_eq!(uid.number(), Some(2));
        assert_eq!(uid.on_branch(), Some((2, 1, 4)));
        assert_eq!(uid.tree_before().as_deref(), Some("2.1.3"));
    }

    #[test]
    fn the_first_version_of_a_branch_follows_the_trunk_version_it_is_made_from() {
        for (tree, before) in [("2.1.1", Some("2")), ("1", None)] {
            let uid: VersionUid =
                format!("8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::{tree}")
                    .parse()
                    .expect("a version uid");
            assert_eq!(uid.tree_before().as_deref(), before);
        }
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
