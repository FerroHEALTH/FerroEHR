// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The writes of a composition from a form: the operational template the
//! form is built from, and the commit of a FLAT document of it.
//!
//! ITS-REST 1.1.0 Definition API: `GET {api}definition/template/adl1.4/
//! {template_id}` answers the operational template as XML. EHR API:
//! `POST {api}ehr/{ehr_id}/composition` creates a composition's first
//! version from a body in the Simplified Formats FLAT media type,
//! `application/openehr.wt.flat+json`, with the template it is an instance
//! of in the `openehr-template-id` header (ITS-REST overview, "Simplified
//! Formats"), and answers its version id in the `ETag`; `PUT {api}ehr/
//! {ehr_id}/composition/{versioned_object_uid}` commits its next version
//! with `If-Match` the version it replaces, from a body in canonical JSON:
//! FLAT carries less than a composition holds (`crate::views::edited`).

use std::collections::BTreeMap;
use std::fmt;

use http::{HeaderValue, Method, StatusCode};
use openehr_its::opt14;
use openehr_its::rest::client::{ClientError, Request, path_segment};
use openehr_its::rest::etag::EntityTag;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::composition::{Format, VersionUid};
use crate::cdr::status::AUDIT_DETAILS;
use crate::cdr::{Cdr, CdrError, Credential};

/// One value of a FLAT document: a JSON string, number or boolean
/// (Simplified Formats `master04`, "FLAT format").
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FlatValue {
    /// A boolean, of a `BOOLEAN` input.
    Boolean(bool),
    /// A whole number, of an `INTEGER` input.
    Integer(i64),
    /// A decimal number, of a `DECIMAL` input.
    Decimal(f64),
    /// Text, of every other input.
    Text(String),
}

impl fmt::Debug for FlatValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Boolean(_) => "Boolean",
            Self::Integer(_) => "Integer",
            Self::Decimal(_) => "Decimal",
            Self::Text(_) => "Text",
        })
    }
}

/// A FLAT document: each FLAT key with its value, `ctx/` keys among them.
pub type FlatDocument = BTreeMap<String, FlatValue>;

/// Why an operational template gave no form.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TemplateError {
    /// The body is no OPT 1.4 document.
    #[error("the operational template does not read as OPT 1.4")]
    Opt(#[source] openehr_its::xml::runtime::XmlError),
    /// The template gives no Web Template.
    #[error("the operational template builds no Web Template")]
    WebTemplate(#[source] openehr_sdt::flat::error::FlatError),
}

impl Cdr {
    /// Reads the ADL 1.4 operational template `template_id` and builds its
    /// Web Template (`GET {api}definition/template/adl1.4/{template_id}` as
    /// `application/xml`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of a
    /// template the CDR does not hold among them, [`CdrError::Template`] for
    /// a body that gives no Web Template, and the errors of the call.
    pub async fn web_template(
        &self,
        credential: &Credential,
        template_id: &str,
    ) -> Result<WebTemplate, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!("/definition/template/adl1.4/{}", path_segment(&template_id)),
        );
        request
            .header("accept", Format::Xml.media_type())
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await?;
        let xml = std::str::from_utf8(answer.body()).map_err(|_not_utf8| CdrError::Shape)?;
        let opt = opt14::from_xml(xml).map_err(|source| CdrError::Template {
            source: TemplateError::Opt(source),
        })?;
        build_web_template(&opt).map_err(|source| CdrError::Template {
            source: TemplateError::WebTemplate(source),
        })
    }

    /// Commits `document`, a FLAT document of the template `template_id`, as
    /// the first version of a new composition of the EHR `ehr_id`, and
    /// answers the version id the CDR gave it
    /// (`POST {api}ehr/{ehr_id}/composition`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`, among them the
    /// `400` of a document the CDR cannot read and the `422` of one the
    /// template refuses, [`CdrError::Shape`] for an answer without the
    /// version id in its `ETag`, and the errors of the call.
    pub async fn create_composition(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        template_id: &str,
        document: &FlatDocument,
    ) -> Result<VersionUid, CdrError> {
        let body = serde_json::to_vec(document).map_err(|source| CdrError::Call {
            source: ClientError::Serialize { source },
        })?;
        let mut request = Request::new(Method::POST, format!("/ehr/{ehr_id}/composition"));
        request.raw_body(
            body,
            Some(HeaderValue::from_static(Format::Flat.media_type())),
        );
        request
            .header("openehr-template-id", template_id)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.commit(credential, request, StatusCode::CREATED).await
    }

    /// Commits `composition` as the next version of the composition whose
    /// latest version is `replaces`, with `audit` as its
    /// `openehr-audit-details`, and answers the version id the CDR gave it
    /// (`PUT {api}ehr/{ehr_id}/composition/{versioned_object_uid}` with
    /// `If-Match` the version it replaces). The body is canonical JSON, the
    /// one form that holds every part of a composition.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `412` of a `replaces` that is no longer the latest version, the `400`
    /// of a composition the CDR cannot read and the `422` of one the
    /// template refuses, [`CdrError::Shape`] for an answer without the
    /// version id in its `ETag`, and the errors of the call.
    pub async fn update_composition(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        replaces: &VersionUid,
        composition: &Composition,
        audit: &str,
    ) -> Result<VersionUid, CdrError> {
        let mut request = Request::new(
            Method::PUT,
            format!("/ehr/{ehr_id}/composition/{}", replaces.object()),
        );
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .and_then(|()| request.header(AUDIT_DETAILS, audit))
            .and_then(|()| request.json_body(composition, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.commit(credential, request, StatusCode::NO_CONTENT)
            .await
    }

    /// Deletes the composition whose latest version is `latest`, with `audit`
    /// as its `openehr-audit-details`, and answers the id of the deleted
    /// version the CDR commits
    /// (`DELETE {api}ehr/{ehr_id}/composition/{uid_based_id}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `409` of a `latest` that is no longer the latest version,
    /// [`CdrError::Shape`] for an answer without the version id in its
    /// `ETag`, and the errors of the call.
    pub async fn delete_composition(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        latest: &VersionUid,
        audit: &str,
    ) -> Result<VersionUid, CdrError> {
        let mut request = Request::new(
            Method::DELETE,
            format!("/ehr/{ehr_id}/composition/{}", path_segment(latest)),
        );
        request
            .header(AUDIT_DETAILS, audit)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.commit(credential, request, StatusCode::NO_CONTENT)
            .await
    }

    /// Sends the commit `request` and reads the committed version's id from
    /// the `ETag` of the `expected` answer.
    async fn commit(
        &self,
        credential: &Credential,
        mut request: Request,
        expected: StatusCode,
    ) -> Result<VersionUid, CdrError> {
        request
            .header("Prefer", "return=minimal")
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(&self.api, request, credential, expected)
            .await?;
        // NOTE: ITS-REST 1.1.0 overview, "ETag and Last-Modified": the ETag of a
        // committed version is its VERSION.uid.value, an OBJECT_VERSION_ID.
        answer
            .header("etag")
            .and_then(|etag| etag.parse::<EntityTag>().ok())
            .and_then(|etag| etag.tag().parse::<VersionUid>().ok())
            .ok_or(CdrError::Shape)
    }
}
