// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR terminology server the care role field takes its codes from.
//!
//! `[terminology.endpoint]` names it, and the viewer asks it one thing: the
//! expansion of the value set of the care roles (`ValueSet/$expand`,
//! <https://hl7.org/fhir/R4B/valueset-operation-expand.html>). The request
//! names the value set alone, never a user or a patient. No openEHR
//! specification governs where a form finds its codes: our own design.

use ferrobridge_term::client::Client;
use ferrobridge_term::config::WireVersion;
use ferrobridge_term::error::Error;
use ferrobridge_term::outcome::{ExpandOutcome, ExpansionContains};
use ferrobridge_term::request::Expansion;
use ferrohealth_smart::config::ServerTls;
use ferrohealth_smart::config::endpoint::EndpointSection;
use http::StatusCode;
use openehr_rm::draft::access_control::terminology::hl7;
use serde::{Deserialize, Serialize};

use crate::cdr::care_write::{CareRole, PARTICIPATION};
use crate::cdr::{Failure, FailureKind};

/// `[terminology]`, the server a form takes its codes from.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminologySection {
    /// `[terminology.endpoint]`, the family's outbound endpoint: the FHIR R4B
    /// base URL (`url`, such as `http://ferroterm:8080/r4b`), the timeout, the
    /// retry, the TLS and the credential.
    pub endpoint: EndpointSection,
}

/// The terminology server, when the site has one.
#[derive(Debug, Clone, Default)]
pub struct Terminology(Option<Client>);

impl Terminology {
    /// The client of the server `section` names, or of none.
    ///
    /// # Errors
    /// Returns [`Error`] when the client refuses the endpoint, its TLS or its
    /// credential.
    pub fn from_section(section: Option<&TerminologySection>) -> Result<Self, Error> {
        section
            .map(|section| {
                Client::from_endpoint(
                    &section.endpoint,
                    "terminology.endpoint",
                    &ServerTls,
                    WireVersion::R4B,
                )
            })
            .transpose()
            .map(Self)
    }

    /// The care roles of the value set at `set`, by their text.
    ///
    /// # Errors
    /// Returns [`FailureKind::Off`] at a site with no terminology server, a
    /// `404` for a value set the server does not hold, and how the call failed
    /// otherwise.
    pub async fn care_roles(&self, set: &str) -> Result<Vec<CareRole>, Failure> {
        let Some(client) = &self.0 else {
            return Err(Failure {
                kind: FailureKind::Off,
                status: None,
            });
        };
        match client.expand(&Expansion::new(set)).await {
            Ok(ExpandOutcome::Expanded(expanded)) => {
                let mut roles = Vec::new();
                selectable(&expanded.contains, &mut roles);
                roles.sort_by_cached_key(|role| (role.text.to_lowercase(), role.code.clone()));
                Ok(roles)
            }
            Ok(ExpandOutcome::NotFound { .. }) => Err(Failure {
                kind: FailureKind::Refused,
                status: Some(StatusCode::NOT_FOUND.as_u16()),
            }),
            Ok(_) => Err(Failure {
                kind: FailureKind::Unreadable,
                status: None,
            }),
            Err(error) => Err(failure(&error)),
        }
    }
}

/// How the page names `error`.
fn failure(error: &Error) -> Failure {
    let status = error.upstream_status();
    let kind = match error {
        Error::Unauthorized { .. } => FailureKind::Forbidden,
        Error::Transport { .. }
        | Error::Timeout { .. }
        | Error::Token { .. }
        | Error::Renewal { .. } => FailureKind::Unreachable,
        _ if status.is_some() => FailureKind::Refused,
        _ => FailureKind::Unreadable,
    };
    Failure {
        kind,
        status: status.map(|status| status.as_u16()),
    }
}

/// Collects the members of `contains` a user can select, each before the ones
/// it nests: FHIR R4B `ValueSet.expansion.contains.abstract` keeps the others
/// for navigation, and an entry without a code only groups.
fn selectable(contains: &[ExpansionContains], roles: &mut Vec<CareRole>) {
    for member in contains {
        if let Some(code) = &member.code
            && member.r#abstract != Some(true)
        {
            let terminology = member.system.as_deref().map_or(PARTICIPATION, |system| {
                hl7::identifier(system).unwrap_or(system)
            });
            roles.push(CareRole {
                text: member.display.as_ref().unwrap_or(code).clone(),
                code: code.clone(),
                terminology: terminology.to_owned(),
            });
        }
        selectable(&member.contains, roles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(system: &str, code: &str, contains: Vec<ExpansionContains>) -> ExpansionContains {
        ExpansionContains {
            system: Some(system.to_owned()),
            version: None,
            code: Some(code.to_owned()),
            display: Some(code.to_lowercase()),
            r#abstract: None,
            inactive: None,
            designations: Vec::new(),
            contains,
        }
    }

    #[test]
    fn an_abstract_member_is_no_role_and_the_ones_it_nests_are() {
        let hl7 = "http://terminology.hl7.org/CodeSystem/v3-ParticipationType";
        let mut group = entry(hl7, "_Group", vec![entry(hl7, "CON", Vec::new())]);
        group.r#abstract = Some(true);
        let mut roles = Vec::new();
        selectable(
            &[group, entry("https://example.org/roles", "OWN", Vec::new())],
            &mut roles,
        );
        let read: Vec<_> = roles
            .iter()
            .map(|role| (role.code.as_str(), role.terminology.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                ("CON", "HL7_ParticipationType"),
                ("OWN", "https://example.org/roles")
            ]
        );
    }

    #[tokio::test]
    async fn a_site_with_no_server_has_no_roles_and_says_it_is_off() {
        let answer = Terminology::default()
            .care_roles("https://example.org")
            .await;
        assert_eq!(answer.expect_err("no server").kind, FailureKind::Off);
    }
}
