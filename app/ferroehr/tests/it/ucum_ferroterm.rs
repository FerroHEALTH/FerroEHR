// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The print symbols of UCUM units from a REAL terminology server: the
//! `FerroTERM` release the shipped stacks pin.
//!
//! The viewer writes a quantity's unit by the `printSymbol` attribute this
//! read carries, so a pin older than the property shows the code again, and
//! no mocked answer can tell (UCUM §1, `ucum-essence.xml`).

use ferroehr::service::terminology::types::TermEntry;

use crate::adl2_vetdf_ferroterm::FerroTerm;
use crate::fixtures::provider;

/// The code system URI of UCUM (<https://hl7.org/fhir/R4/ucum.html>).
const UCUM: &str = "http://unitsofmeasure.org";

#[tokio::test]
async fn the_pinned_ferroterm_answers_the_print_symbol_of_a_unit() {
    let ferroterm = FerroTerm::start().await;
    let terminology = provider(&ferroterm.base);
    for (code, symbol) in [("mm[Hg]", "mm\u{a0}Hg"), ("Cel", "°C")] {
        let extract = terminology
            .get_term(UCUM, code, &["printSymbol".to_owned()], None)
            .await
            .expect("the pinned FerroTERM knows the unit");
        let entry = extract.terms.expect("the extract holds terms").remove(code);
        let Some(TermEntry::Defined(term)) = entry else {
            panic!("{code} is a defined term, got {entry:?}");
        };
        assert_eq!(
            term.attributes
                .expect("the named attributes")
                .get("printSymbol")
                .map(String::as_str),
            Some(symbol),
            "{code}"
        );
    }
}
