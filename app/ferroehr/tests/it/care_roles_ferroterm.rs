// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The care roles from a REAL terminology server: the `FerroTERM` release the
//! shipped stacks pin, over the terminology files they load.
//!
//! The viewer offers the members of HL7's `v3-ParticipationType` where the
//! access policy binds no value set of its own. A stack whose server does not
//! hold that set answers the viewer `404`, which no mocked answer shows.

use ferroehr::error::ServiceError;
use ferroehr::service::terminology::types::TermEntry;

use crate::adl2_vetdf_ferroterm::FerroTerm;
use crate::fixtures::provider;

/// The code system identifier the draft access control package, Terminology,
/// gives HL7's participation types.
const PARTICIPATION: &str = "HL7_ParticipationType";

#[tokio::test]
async fn the_shipped_terminology_lists_hl7s_care_roles() {
    let ferroterm = FerroTerm::start().await;
    let extract = provider(&ferroterm.base)
        .get_value_set(
            PARTICIPATION,
            "http://terminology.hl7.org/ValueSet/v3-ParticipationType",
        )
        .await
        .expect("the shipped files hold the value set of the care roles");
    let terms = extract.terms.expect("the extract holds terms");
    assert!(terms.len() > 1, "{} care roles", terms.len());
    for code in ["PART", "RESP", "ATND", "CON"] {
        let Some(TermEntry::Defined(term)) = terms.get(code) else {
            panic!("{code} is a care role, got {:?}", terms.get(code));
        };
        assert_eq!(term.code_system.as_deref(), Some(PARTICIPATION), "{code}");
        assert!(!term.text.is_empty(), "{code} has a text");
    }
    for grouper in [
        "_ParticipationAncillary",
        "_ParticipationInformationGenerator",
    ] {
        let Some(TermEntry::Defined(term)) = terms.get(grouper) else {
            panic!("{grouper} is a member, got {:?}", terms.get(grouper));
        };
        let marked = term.attributes.as_ref().and_then(|a| a.get("abstract"));
        assert_eq!(marked.map(String::as_str), Some("true"), "{grouper}");
    }
}

#[tokio::test]
async fn a_value_set_the_server_does_not_hold_is_a_refusal_and_no_empty_list() {
    let ferroterm = FerroTerm::start().await;
    let answer = provider(&ferroterm.base)
        .get_value_set(
            PARTICIPATION,
            "http://terminology.example.test/ValueSet/not-loaded",
        )
        .await;
    assert!(
        matches!(answer, Err(ServiceError::NotFound(_))),
        "{answer:?}"
    );
}
