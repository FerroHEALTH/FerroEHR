// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The print symbol of a quantity's UCUM unit, as the CDR's terminology
//! extension answers it from the terminology server.
//!
//! `DV_QUANTITY.units` holds the UCUM code (`mm[Hg]`, `Cel`), and UCUM gives
//! each unit a print symbol for display (`mm Hg`, `°C`) (RM 1.2.0
//! `data_types`, `DV_QUANTITY`; UCUM, "The Unified Code for Units of
//! Measure", the `printSymbol` of `ucum-essence.xml`). The viewer asks the
//! CDR's `GET {extensions}terminology/{terminology_id}/term/{code}` with
//! `attribute=printSymbol`, which the CDR answers from the terminology
//! server's `CodeSystem/$lookup`; no unit table is kept here. A unit the CDR
//! answers no symbol for keeps its code on the page.

use std::collections::{BTreeMap, BTreeSet};

use http::{Method, StatusCode};
use openehr_its::rest::client::{Request, path_segment};
use serde::Deserialize;

use crate::cdr::{Cdr, CdrError, Credential};

/// UCUM's code system URI, the terminology id the CDR routes to the
/// terminology server (HL7, "Using UCUM with FHIR").
pub const UCUM: &str = "http://unitsofmeasure.org";

/// The UCUM attribute that holds a unit's print symbol.
const PRINT_SYMBOL: &str = "printSymbol";

/// The part of the CDR's term extract this read needs.
#[derive(Deserialize)]
struct Extract {
    /// The terms, by code.
    #[serde(default)]
    terms: BTreeMap<String, Term>,
}

/// One term of the extract, with the attributes the read named.
#[derive(Deserialize)]
struct Term {
    /// The attribute values the term carries, by name.
    #[serde(default)]
    attributes: BTreeMap<String, String>,
}

impl Cdr {
    /// The print symbol of the UCUM unit `code`, `None` when the term
    /// carries none.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, among them the
    /// `404` of a unit the terminology server does not know or of a CDR
    /// without its terminology extension, and the errors of the call.
    async fn print_symbol(
        &self,
        credential: &Credential,
        code: &str,
    ) -> Result<Option<String>, CdrError> {
        let mut request = Request::new(
            Method::GET,
            format!(
                "/terminology/{}/term/{}",
                path_segment(&UCUM),
                path_segment(&code)
            ),
        );
        request.query("attribute", PRINT_SYMBOL);
        let answer = self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await?;
        let mut extract: Extract = super::decode(&answer)?;
        Ok(extract
            .terms
            .remove(code)
            .and_then(|mut term| term.attributes.remove(PRINT_SYMBOL)))
    }

    /// The print symbol of each UCUM unit of `codes` the CDR answers one
    /// for, by code. A unit it answers none for, or whose read fails, is
    /// left out, so the page writes its code; a failure other than the `404`
    /// of an unknown unit or a CDR without its terminology extension is
    /// logged by its kind and status.
    pub async fn print_symbols(
        &self,
        credential: &Credential,
        codes: BTreeSet<String>,
    ) -> BTreeMap<String, String> {
        let reads =
            futures::future::join_all(codes.iter().map(|code| self.print_symbol(credential, code)))
                .await;
        let mut symbols = BTreeMap::new();
        for (code, read) in codes.into_iter().zip(reads) {
            match read {
                Ok(Some(symbol)) => {
                    symbols.insert(code, symbol);
                }
                Ok(None) => {}
                Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => {}
                Err(error) => {
                    let failure = error.failure();
                    tracing::warn!(read = "unit print symbol", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                }
            }
        }
        symbols
    }
}
