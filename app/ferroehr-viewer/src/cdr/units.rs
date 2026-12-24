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

use crate::cdr::{Cdr, Credential};

/// UCUM's code system URI, the terminology id the CDR routes to the
/// terminology server (HL7, "Using UCUM with FHIR").
pub const UCUM: &str = "http://unitsofmeasure.org";

/// The UCUM attribute that holds a unit's print symbol.
const PRINT_SYMBOL: &str = "printSymbol";

impl Cdr {
    /// The print symbol of each UCUM unit of `codes` the CDR answers one
    /// for, by code. A unit it answers none for is left out, so the page
    /// writes its code.
    pub async fn print_symbols(
        &self,
        credential: &Credential,
        codes: BTreeSet<String>,
    ) -> BTreeMap<String, String> {
        self.terms(credential, UCUM, codes, Some(PRINT_SYMBOL))
            .await
            .into_iter()
            .filter_map(|(code, mut term)| Some((code, term.attributes.remove(PRINT_SYMBOL)?)))
            .collect()
    }
}
