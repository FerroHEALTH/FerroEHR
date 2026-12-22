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
//! with `If-Match` the version it replaces.

use std::collections::BTreeMap;
use std::fmt;

use http::{HeaderValue, Method, StatusCode};
use openehr_its::opt14;
use openehr_its::rest::client::{ClientError, Request, path_segment};
use openehr_its::rest::etag::EntityTag;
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
        let request = Request::new(Method::POST, format!("/ehr/{ehr_id}/composition"));
        self.commit_flat(
            credential,
            request,
            template_id,
            document,
            StatusCode::CREATED,
        )
        .await
    }

    /// Commits `document`, a FLAT document of the template `template_id`, as
    /// the next version of the composition whose latest version is
    /// `replaces`, with `audit` as its `openehr-audit-details`, and answers
    /// the version id the CDR gave it
    /// (`PUT {api}ehr/{ehr_id}/composition/{versioned_object_uid}` with
    /// `If-Match` naming `replaces`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `412` of a version that is no longer the latest, the `400` of a
    /// document the CDR cannot read and the `422` of one the template
    /// refuses, [`CdrError::Shape`] for an answer without the version id in
    /// its `ETag`, and the errors of the call.
    pub async fn update_composition(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        replaces: &VersionUid,
        template_id: &str,
        document: &FlatDocument,
        audit: &str,
    ) -> Result<VersionUid, CdrError> {
        let mut request = Request::new(
            Method::PUT,
            format!("/ehr/{ehr_id}/composition/{}", replaces.object()),
        );
        request
            .header("If-Match", &format!("\"{replaces}\""))
            .and_then(|()| request.header(AUDIT_DETAILS, audit))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.commit_flat(
            credential,
            request,
            template_id,
            document,
            StatusCode::NO_CONTENT,
        )
        .await
    }

    /// Sends `request` with `document` as its FLAT body, of the template
    /// `template_id`, and reads the committed version's id from the `ETag`
    /// of the `expected` answer.
    async fn commit_flat(
        &self,
        credential: &Credential,
        mut request: Request,
        template_id: &str,
        document: &FlatDocument,
        expected: StatusCode,
    ) -> Result<VersionUid, CdrError> {
        let body = serde_json::to_vec(document).map_err(|source| CdrError::Call {
            source: ClientError::Serialize { source },
        })?;
        request.raw_body(
            body,
            Some(HeaderValue::from_static(Format::Flat.media_type())),
        );
        request
            .header("openehr-template-id", template_id)
            .and_then(|()| request.header("Prefer", "return=minimal"))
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

    /// Reads the version `uid` of a composition of the EHR `ehr_id` as a
    /// FLAT document (`GET {api}ehr/{ehr_id}/composition/{uid}` as
    /// `application/openehr.wt.flat+json`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] for a body that is no FLAT document, and the
    /// errors of the call.
    pub async fn flat_composition(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
    ) -> Result<FlatDocument, CdrError> {
        let text = self
            .composition_text(credential, ehr_id, uid, Format::Flat)
            .await?;
        serde_json::from_str(&text).map_err(|_not_flat| CdrError::Shape)
    }
}

#[cfg(test)]
mod tests {
    use super::{FlatDocument, FlatValue};

    #[test]
    fn a_document_writes_each_value_as_its_json_kind() {
        let document = FlatDocument::from([
            (String::from("t/a|magnitude"), FlatValue::Decimal(37.5)),
            (String::from("t/b"), FlatValue::Integer(3)),
            (String::from("t/c"), FlatValue::Boolean(true)),
            (
                String::from("t/d|code"),
                FlatValue::Text(String::from("at0001")),
            ),
        ]);
        assert_eq!(
            serde_json::to_string(&document).expect("a document serializes"),
            r#"{"t/a|magnitude":37.5,"t/b":3,"t/c":true,"t/d|code":"at0001"}"#
        );
    }

    #[test]
    fn a_value_debugs_as_its_kind_alone() {
        assert_eq!(
            format!("{:?}", FlatValue::Text(String::from("a reading"))),
            "Text"
        );
    }
}
