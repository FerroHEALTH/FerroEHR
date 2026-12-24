// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The terminologies the CDR answers for.
//!
//! `GET {extensions}terminology/{terminology_id}/concept` searches a
//! terminology by text and `…/concept/{code}` answers one concept with its
//! parents and children; `…/subsumes` tests one code under another;
//! `…/value_set` lists the value sets, `…/value_set/{value_set_id}` answers one
//! set's codes, `…/count` how many it holds and `…/validate` whether it holds a
//! code; `…/term/{code}` answers one term. All are the CDR's own extension: the
//! CDR answers the openEHR terminology itself and asks its terminology server
//! for every other one. The viewer keeps no table of codes, so a code without a
//! term stands on the page as the code it is.

use std::collections::{BTreeMap, BTreeSet};

use http::{Method, StatusCode};
use openehr_its::rest::client::{Request, path_segment};
use serde::{Deserialize, Serialize};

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
    /// The code system it is from, when the set is one of the terminology
    /// server.
    pub code_system: Option<String>,
}

/// The terminology id a read of the terminology server is asked under when
/// it is about no code system: the CDR hands every id it does not know itself
/// to the server.
pub const SERVER: &str = "fhir";

/// One concept a search found.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Found {
    /// Its code.
    pub code: String,
    /// Its text, `None` when the terminology gives none.
    pub text: Option<String>,
    /// Whether it is out of use, `None` when the terminology does not say.
    pub inactive: Option<bool>,
}

/// A page of the concepts a search found.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FoundPage {
    /// How many match, `None` when the server does not say.
    pub total: Option<u64>,
    /// The concepts of the page.
    pub concepts: Vec<Found>,
}

/// A concept beside another in its hierarchy.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Neighbour {
    /// Its code.
    pub code: String,
    /// Its text, `None` when the server answered the code alone.
    pub text: Option<String>,
}

/// One more name of a concept.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Designation {
    /// Its language, `None` when the terminology names none.
    pub language: Option<String>,
    /// How the name is used, `None` when the terminology does not say.
    pub r#use: Option<String>,
    /// The name.
    pub text: String,
}

/// One concept with its names, its parents and its children.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Concept {
    /// Its code.
    pub code: String,
    /// Its preferred text, `None` when the terminology gives none.
    pub text: Option<String>,
    /// Its other names.
    pub designations: Vec<Designation>,
    /// The concepts directly above it.
    pub parents: Vec<Neighbour>,
    /// The concepts directly below it.
    pub children: Vec<Neighbour>,
}

/// One value set of a list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ListedValueSet {
    /// Its id, a canonical URL on a terminology server.
    pub value_set_id: String,
    /// Its title, `None` when it has none.
    pub title: Option<String>,
    /// Its version, `None` when it has none.
    pub version: Option<String>,
}

/// A page of value sets.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ListedValueSets {
    /// How many match, `None` when the server does not say.
    pub total: Option<u64>,
    /// The value sets of the page.
    pub value_sets: Vec<ListedValueSet>,
    /// What asks for the next page, `None` on the last.
    pub cursor: Option<String>,
}

/// The CDR's answer to a subsumption test.
#[derive(Debug, Clone, Copy, Deserialize)]
struct Subsumption {
    subsumes: bool,
}

/// The CDR's answer to a count.
#[derive(Debug, Clone, Copy, Deserialize)]
struct Count {
    count: Option<u64>,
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

/// The path of the terminology `terminology_id`, below the extensions.
fn terminology_path(terminology_id: &str) -> String {
    format!("/terminology/{}", path_segment(&terminology_id))
}

impl Cdr {
    /// Reads `request` below the extensions as a `T`.
    async fn extension<T: serde::de::DeserializeOwned>(
        &self,
        credential: &Credential,
        request: Request,
    ) -> Result<T, CdrError> {
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// The page of `fetch` concepts of `terminology_id` after `offset` whose
    /// text matches `filter`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `404` of an unknown terminology, and the errors of the call.
    pub async fn concepts(
        &self,
        credential: &Credential,
        terminology_id: &str,
        filter: &str,
        offset: u32,
        fetch: u16,
    ) -> Result<FoundPage, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!("{}/concept", terminology_path(terminology_id)),
        );
        request.query("filter", filter);
        request.query("offset", offset);
        request.query("fetch", fetch);
        self.extension(credential, request).await
    }

    /// The concept `code` of `terminology_id`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `404` of an unknown code, and the errors of the call.
    pub async fn concept(
        &self,
        credential: &Credential,
        terminology_id: &str,
        code: &str,
    ) -> Result<Concept, CdrError> {
        let request = Request::new(
            Method::GET,
            format!(
                "{}/concept/{}",
                terminology_path(terminology_id),
                path_segment(&code)
            ),
        );
        self.extension(credential, request).await
    }

    /// Whether `code` lies below `above` in `terminology_id`; a code does not
    /// lie below itself.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn subsumes(
        &self,
        credential: &Credential,
        terminology_id: &str,
        above: &str,
        code: &str,
    ) -> Result<bool, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!("{}/subsumes", terminology_path(terminology_id)),
        );
        request.query("ref_code", above);
        request.query("candidate", code);
        let answer: Subsumption = self.extension(credential, request).await?;
        Ok(answer.subsumes)
    }

    /// The value sets of `terminology_id` whose title starts with `title`,
    /// from the page `cursor` asks for.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `400` of a cursor that no longer holds, and the errors of the call.
    pub async fn value_sets(
        &self,
        credential: &Credential,
        terminology_id: &str,
        title: Option<&str>,
        cursor: Option<&str>,
        fetch: u16,
    ) -> Result<ListedValueSets, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!("{}/value_set", terminology_path(terminology_id)),
        );
        if let Some(title) = title {
            request.query("title", title);
        }
        if let Some(cursor) = cursor {
            request.query("cursor", cursor);
        }
        request.query("fetch", fetch);
        self.extension(credential, request).await
    }

    /// How many codes the value set `value_set_id` holds, `None` when the
    /// terminology server does not say.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn value_set_count(
        &self,
        credential: &Credential,
        terminology_id: &str,
        value_set_id: &str,
    ) -> Result<Option<u64>, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("{}/count", value_set_path(terminology_id, value_set_id)),
        );
        let answer: Count = self.extension(credential, request).await?;
        Ok(answer.count)
    }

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
        self.extension(credential, request).await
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
        let answer: Validity = self.extension(credential, request).await?;
        Ok(answer.valid)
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
            format!("{}/term/{}", terminology_path(system), path_segment(&code)),
        );
        if let Some(attribute) = attribute {
            request.query("attribute", attribute);
        }
        let extract: Extract = self.extension(credential, request).await?;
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
