// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's item tags: the read of every tag in the EHR, the read and the
//! replacement of one target's tags, the removal of a key, and the names
//! and dates of the record's compositions a tag is drawn on.
//!
//! ITS-REST 1.1.0 EHR API, item tags: `GET {api}ehr/{ehr_id}/tags` answers
//! every `ITEM_TAG` of the EHR, `GET` and `PUT` on
//! `{api}ehr/{ehr_id}/{composition|ehr_status}/{uid_based_id}/tags` read and
//! replace a target's whole list, and `DELETE .../tags/{key}` removes every
//! tag under a key. A tag carries no version, so the replacement names the
//! list it was made from by the `ETag` the CDR gave it.

use std::collections::BTreeMap;

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request, path_segment};
use openehr_its::rest::generated::common::UpdateItemTag;
use openehr_rm::v1_2::common::tags::item_tag::ItemTag;
use uuid::Uuid;

use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The version id, the name and the start time of each of the record's
/// compositions, newest first.
pub const COMPOSITIONS: &str = "SELECT c/uid/value, c/name/value, c/context/start_time/value \
     FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr_id \
     ORDER BY c/context/start_time/value DESC";

/// The kind of object a tag is written on, the path segment of its tags.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, laravel::Enum,
)]
#[serde(rename_all = "camelCase")]
pub enum On {
    /// A composition (`.../composition/{uid_based_id}/tags`).
    Composition,
    /// The `EHR_STATUS` (`.../ehr_status/{uid_based_id}/tags`).
    EhrStatus,
}

impl On {
    /// The path segment of the object's resource.
    fn segment(self) -> &'static str {
        match self {
            Self::Composition => "composition",
            Self::EhrStatus => "ehr_status",
        }
    }
}

/// One object's tags, and the `ETag` of the list as the CDR sent it, `None`
/// from a CDR that gives none.
pub struct TargetTags {
    /// The tags.
    pub tags: Vec<ItemTag>,
    /// The `ETag` header.
    pub etag: Option<String>,
}

impl std::fmt::Debug for TargetTags {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TargetTags")
            .field("tags", &self.tags.len())
            .field("etag", &self.etag)
            .finish()
    }
}

/// One of the record's compositions as a tag names it.
#[derive(Clone, PartialEq, Eq)]
pub struct Named {
    /// The latest version's id.
    pub version: String,
    /// The composition's name.
    pub name: String,
    /// The start of its context, an ISO 8601 date and time.
    pub start: Option<String>,
}

impl std::fmt::Debug for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Named")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl Cdr {
    /// Reads every item tag of the EHR `ehr_id`
    /// (`GET {api}ehr/{ehr_id}/tags`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of an
    /// EHR the CDR does not hold among them, and the errors of the call.
    pub async fn tags(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Vec<ItemTag>, CdrError> {
        self.send(
            Request::new(Method::GET, format!("/ehr/{ehr_id}/tags")),
            credential,
        )
        .await
    }

    /// Reads the tags of the object `uid` of kind `on`
    /// (`GET {api}ehr/{ehr_id}/{on}/{uid}/tags`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of an
    /// object the CDR does not hold among them, and the errors of the call.
    pub async fn target_tags(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        on: On,
        uid: &str,
    ) -> Result<TargetTags, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/ehr/{ehr_id}/{}/{}/tags", on.segment(), path_segment(&uid)),
        );
        let answer = self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await?;
        Ok(TargetTags {
            tags: decode(&answer)?,
            etag: answer.header("etag"),
        })
    }

    /// Replaces the tags of the object `uid` of kind `on` with `tags`
    /// (`PUT {api}ehr/{ehr_id}/{on}/{uid}/tags`), only over the list `etag`
    /// names when there is one.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, the `412` of a
    /// list that changed since among them, and the errors of the call.
    pub async fn put_tags(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        on: On,
        uid: &str,
        tags: &[UpdateItemTag],
        etag: Option<&str>,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(
            Method::PUT,
            format!("/ehr/{ehr_id}/{}/{}/tags", on.segment(), path_segment(&uid)),
        );
        request
            .header("Prefer", "return=minimal")
            .and_then(|()| etag.map_or(Ok(()), |etag| request.header("If-Match", etag)))
            .and_then(|()| request.json_body(&tags, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.api, request, credential, StatusCode::NO_CONTENT)
            .await
            .map(drop)
    }

    /// Removes every tag under `key` from the object `uid` of kind `on`
    /// (`DELETE {api}ehr/{ehr_id}/{on}/{uid}/tags/{key}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, and the errors
    /// of the call.
    pub async fn delete_tag(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        on: On,
        uid: &str,
        key: &str,
    ) -> Result<(), CdrError> {
        let request = Request::new(
            Method::DELETE,
            format!(
                "/ehr/{ehr_id}/{}/{}/tags/{}",
                on.segment(),
                path_segment(&uid),
                path_segment(&key)
            ),
        );
        self.answer(&self.api, request, credential, StatusCode::NO_CONTENT)
            .await
            .map(drop)
    }

    /// The record's compositions, newest first, by the uid of their
    /// versioned object.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for a refused query and
    /// [`CdrError::Shape`] for a result set of another shape.
    pub async fn composition_names(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Vec<(Uuid, Named)>, CdrError> {
        let none = BTreeMap::<&str, String>::new();
        let set = self
            .query(credential, Scope::Record(ehr_id), COMPOSITIONS, &none)
            .await?;
        set.rows
            .into_iter()
            .map(|row| match row.as_slice() {
                [uid, name, start] => {
                    let (Some(version), Some(name)) = (uid.as_str(), name.as_str()) else {
                        return Err(CdrError::Shape);
                    };
                    let object = version
                        .split("::")
                        .next()
                        .and_then(|object| object.parse::<Uuid>().ok())
                        .ok_or(CdrError::Shape)?;
                    Ok((
                        object,
                        Named {
                            version: version.to_owned(),
                            name: name.to_owned(),
                            start: start.as_str().map(str::to_owned),
                        },
                    ))
                }
                _ => Err(CdrError::Shape),
            })
            .collect()
    }
}
