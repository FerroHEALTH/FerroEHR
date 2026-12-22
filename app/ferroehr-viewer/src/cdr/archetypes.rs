// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetypes the CDR stores, by ADL release.
//!
//! `GET {api}definition/archetype/adl1.4` and `…/adl2` answer the stored
//! archetype ids, `…/summaries` below each the archetypes with their facts,
//! and `…/{archetype_id}` one source. All are the CDR's own extension: the
//! released Definition API puts no archetype on the wire.

use http::{Method, StatusCode};
use openehr_its::rest::client::{Request, path_segment};
use serde::Deserialize;

use crate::cdr::dashboard::Adl;
use crate::cdr::template::accepting;
use crate::cdr::{Cdr, CdrError, Credential, text};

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
        self.send(
            Request::new(
                Method::GET,
                format!("/definition/archetype/{}", adl.segment()),
            ),
            credential,
        )
        .await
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
        self.send(
            Request::new(
                Method::GET,
                format!("/definition/archetype/{}/summaries", adl.segment()),
            ),
            credential,
        )
        .await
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
                .answer(&self.api, request, credential, StatusCode::OK)
                .await?,
        )
    }
}
