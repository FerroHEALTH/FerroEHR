// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The terminologies the CDR answers for.
//!
//! `GET {extensions}terminology/{terminology_id}/value_set/{value_set_id}`
//! answers a value set's codes and `…/validate` whether it holds one code;
//! `…/term/{code}` below the terminology answers one term. All are the CDR's
//! own extension: it answers the openEHR terminology itself and asks its
//! terminology server for every other one. The viewer keeps no table of codes,
//! so a code without a term stands on the page as the code it is.

use std::collections::{BTreeMap, BTreeSet};

use http::{Method, StatusCode};
use openehr_its::rest::client::{Request, path_segment};
use serde::Deserialize;

use crate::cdr::{Cdr, CdrError, Credential, decode};

/// SNOMED CT's code system URI (HL7, "Using SNOMED CT with FHIR").
pub const SNOMED_CT: &str = "http://snomed.info/sct";

/// The codes of a value set, as the CDR extracts them from its terminology.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Extract {
    /// The version of the terminology, when the CDR knows it.
    pub terminology_version: Option<String>,
    /// The terms by code; `None` when the set holds no code.
    pub terms: Option<BTreeMap<String, Term>>,
}

/// One term of an [`Extract`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Term {
    /// Its code.
    pub code: String,
    /// Its text; the CDR leaves it out for a bare code.
    pub text: Option<String>,
    /// The attribute values the read named, by name.
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

/// The CDR's answer to a membership check.
#[derive(Debug, Clone, Copy, Deserialize)]
struct Validity {
    valid: bool,
}

/// The path of the value set `value_set_id` of `terminology_id`, below the
/// extensions.
fn value_set_path(terminology_id: &str, value_set_id: &str) -> String {
    format!(
        "/terminology/{}/value_set/{}",
        path_segment(&terminology_id),
        path_segment(&value_set_id)
    )
}

impl Cdr {
    /// Reads the codes of the value set `value_set_id` of `terminology_id`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `404` of an unknown value set or of a CDR whose terminology surface is
    /// off, and the errors of the call.
    pub async fn value_set(
        &self,
        credential: &Credential,
        terminology_id: &str,
        value_set_id: &str,
    ) -> Result<Extract, CdrError> {
        let request = Request::new(Method::GET, value_set_path(terminology_id, value_set_id));
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Whether the value set `value_set_id` holds `code` of the code system
    /// `terminology_id`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn value_set_holds(
        &self,
        credential: &Credential,
        terminology_id: &str,
        value_set_id: &str,
        code: &str,
    ) -> Result<bool, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!("{}/validate", value_set_path(terminology_id, value_set_id)),
        );
        request.query("candidate_code", code);
        let answer = self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await?;
        decode::<Validity>(&answer).map(|answer| answer.valid)
    }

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
        let extract: Extract = decode(&answer)?;
        Ok(extract.terms.and_then(|mut terms| terms.remove(code)))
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
