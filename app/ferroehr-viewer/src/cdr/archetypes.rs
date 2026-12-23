// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetypes the CDR stores, by ADL release.
//!
//! `GET {ext}definition/archetype/adl1.4` and `…/adl2` answer the stored
//! archetype ids, `…/summaries` below each the archetypes with their facts,
//! and `…/{archetype_id}` one source; a `POST` to a list stores one. All are
//! the CDR's own extension, served below `extensions/v1`: the released
//! Definition API puts no archetype on the wire.

use http::{HeaderValue, Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request, path_segment};
use serde::Deserialize;

use crate::cdr::dashboard::Adl;
use crate::cdr::template::accepting;
use crate::cdr::{Cdr, CdrError, Credential, decode, text};

/// One stored archetype with its facts, as the CDR lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Summary {
    /// Its id, or its HRID.
    pub archetype_id: String,
    /// The text of its concept code in its original language.
    pub concept: Option<String>,
    /// Its `RESOURCE_DESCRIPTION.lifecycle_state`.
    pub lifecycle_state: Option<String>,
    /// When the CDR stored it.
    pub created_timestamp: String,
    /// The ids of the templates that use it.
    pub templates: Vec<String>,
}

impl Cdr {
    /// Lists the ids of the archetypes of `adl` the CDR stores.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn archetype_ids(
        &self,
        credential: &Credential,
        adl: Adl,
    ) -> Result<Vec<String>, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/definition/archetype/{}", adl.segment()),
        );
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Lists the archetypes of `adl` the CDR stores with their facts.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn archetype_summaries(
        &self,
        credential: &Credential,
        adl: Adl,
    ) -> Result<Vec<Summary>, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/definition/archetype/{}/summaries", adl.segment()),
        );
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Uploads the ADL source `content` of an archetype of `adl` as
    /// `text/plain` and answers the id the CDR stored it under. The CDR
    /// replaces a stored ADL 1.4 archetype of the same id and refuses a stored
    /// ADL 2 one; `Prefer: return=representation` has a refusal name each
    /// violation.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`, among them the
    /// `409` of an ADL 2 id the CDR holds and the `400` or `422` of a file it
    /// refuses, and the errors of the call.
    pub async fn upload_archetype(
        &self,
        credential: &Credential,
        adl: Adl,
        content: Vec<u8>,
    ) -> Result<String, CdrError> {
        let mut request = Request::new(
            Method::POST,
            format!("/definition/archetype/{}", adl.segment()),
        );
        request.raw_body(content, Some(HeaderValue::from_static("text/plain")));
        request
            .header("Accept", "application/json")
            .map_err(|source: ClientError| CdrError::Call { source })?;
        request
            .header("Prefer", "return=representation")
            .map_err(|source: ClientError| CdrError::Call { source })?;
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::CREATED)
                .await?,
        )
    }

    /// Reads the ADL source of the archetype `archetype_id` of `adl`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] for a body that is no text, and the errors of the
    /// call.
    pub async fn archetype_source(
        &self,
        credential: &Credential,
        adl: Adl,
        archetype_id: &str,
    ) -> Result<String, CdrError> {
        let request = accepting(
            format!(
                "/definition/archetype/{}/{}",
                adl.segment(),
                path_segment(&archetype_id)
            ),
            "text/plain",
        )?;
        text(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }
}
