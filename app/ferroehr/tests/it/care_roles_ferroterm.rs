// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The care roles from a REAL terminology server: the `FerroTERM` release the
//! shipped stacks pin, over the terminology files they load.
//!
//! The viewer offers the members of HL7's `v3-ParticipationType` where the
//! access policy binds no value set of its own, asked of the server with the
//! client used here. A stack whose server does not hold that set offers the
//! general role alone, which no mocked answer shows.

use ferrobridge_term::client::Client;
use ferrobridge_term::config::WireVersion;
use ferrobridge_term::outcome::{ExpandOutcome, ExpansionContains};
use ferrobridge_term::request::Expansion;
use ferroehr::error::ServiceError;
use ferrohealth_smart::config::ServerTls;
use ferrohealth_smart::config::endpoint::EndpointSection;

use crate::adl2_vetdf_ferroterm::FerroTerm;
use crate::fixtures::provider;

/// The code system of HL7's participation types.
const PARTICIPATION: &str = "http://terminology.hl7.org/CodeSystem/v3-ParticipationType";

/// `members` and every member below them.
fn all(members: &[ExpansionContains]) -> Vec<&ExpansionContains> {
    members
        .iter()
        .flat_map(|member| std::iter::once(member).chain(all(&member.contains)))
        .collect()
}

#[tokio::test]
async fn the_shipped_terminology_lists_hl7s_care_roles() {
    let ferroterm = FerroTerm::start().await;
    let endpoint = EndpointSection {
        url: ferrohealth_secret::secret_url::SecretUrl::new(ferroterm.base.as_str()),
        ..EndpointSection::default()
    };
    let client = Client::from_endpoint(&endpoint, "endpoint", &ServerTls, WireVersion::R4B)
        .expect("the client builds");
    let asked = Expansion::new("http://terminology.hl7.org/ValueSet/v3-ParticipationType");
    let answer = client.expand(&asked).await.expect("the server answers");
    let ExpandOutcome::Expanded(expanded) = answer else {
        panic!("the shipped files hold the value set of the care roles, got {answer:?}");
    };
    let members = all(&expanded.contains);
    let member = |code: &str| {
        let found = members
            .iter()
            .find(|member| member.code.as_deref() == Some(code));
        *found.unwrap_or_else(|| panic!("{code} is a member"))
    };
    for code in ["PART", "RESP", "ATND", "CON"] {
        let role = member(code);
        assert_eq!(role.system.as_deref(), Some(PARTICIPATION), "{code}");
        assert!(
            role.display.as_ref().is_some_and(|text| !text.is_empty()),
            "{code} has a text"
        );
    }
    for grouper in [
        "_ParticipationAncillary",
        "_ParticipationInformationGenerator",
    ] {
        assert_eq!(member(grouper).r#abstract, Some(true), "{grouper}");
    }
}

#[tokio::test]
async fn a_value_set_the_server_does_not_hold_is_a_refusal_and_no_empty_list() {
    let ferroterm = FerroTerm::start().await;
    let answer = provider(&ferroterm.base)
        .get_value_set("http://terminology.example.test/ValueSet/not-loaded")
        .await;
    assert!(
        matches!(answer, Err(ServiceError::NotFound(_))),
        "{answer:?}"
    );
}
