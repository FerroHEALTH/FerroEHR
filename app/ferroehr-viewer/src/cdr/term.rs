// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The terms of a code system, as the CDR's terminology extension answers
//! them from the terminology server
//! (`GET {extensions}terminology/{terminology_id}/term/{code}`, its
//! `CodeSystem/$lookup`).
//!
//! The viewer keeps no table of codes: a code the CDR answers no term for
//! stands on the page as the code it is.

use std::collections::{BTreeMap, BTreeSet};

use http::{Method, StatusCode};
use openehr_its::rest::client::{Request, path_segment};
use serde::Deserialize;

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// SNOMED CT's code system URI (HL7, "Using SNOMED CT with FHIR").
pub const SNOMED_CT: &str = "http://snomed.info/sct";

/// The part of the CDR's term extract these reads need.
#[derive(Deserialize)]
struct Extract {
    /// The terms, by code.
    #[serde(default)]
    terms: BTreeMap<String, Term>,
}

/// One term, with the attributes the read named.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Term {
    /// Its text.
    #[serde(default)]
    pub text: Option<String>,
    /// The attribute values it carries, by name.
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

impl Cdr {
    /// The term `code` of the code system `system` with the attribute
    /// `attribute`, `None` when the extract holds none.
    async fn term(
        &self,
        credential: &Credential,
        system: &str,
        code: &str,
        attribute: Option<&str>,
    ) -> Result<Option<Term>, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!(
                "/terminology/{}/term/{}",
                path_segment(&system),
                path_segment(&code)
            ),
        );
        if let Some(attribute) = attribute {
            request.query("attribute", attribute);
        }
        let answer = self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await?;
        let mut extract: Extract = decode(&answer)?;
        Ok(extract.terms.remove(code))
    }

    /// Each term of `codes` in the code system `system` the CDR answers, by
    /// code, with the attribute `attribute`. A code it answers no term for,
    /// or whose read fails, is left out, so the page writes the code; a
    /// failure other than the `404` of an unknown code or a CDR without its
    /// terminology extension is logged by its kind and status.
    pub async fn terms(
        &self,
        credential: &Credential,
        system: &str,
        codes: BTreeSet<String>,
        attribute: Option<&str>,
    ) -> BTreeMap<String, Term> {
        let reads = futures::future::join_all(
            codes
                .iter()
                .map(|code| self.term(credential, system, code, attribute)),
        )
        .await;
        let mut terms = BTreeMap::new();
        for (code, read) in codes.into_iter().zip(reads) {
            match read {
                Ok(Some(term)) => {
                    terms.insert(code, term);
                }
                Ok(None) => {}
                Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => {}
                Err(error) => {
                    let failure = error.failure();
                    tracing::warn!(read = "term", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                }
            }
        }
        terms
    }
}
