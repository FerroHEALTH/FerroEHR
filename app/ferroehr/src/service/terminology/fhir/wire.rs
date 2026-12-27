// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The calls to the FHIR terminology server through `ferrobridge-term`.

use std::collections::BTreeSet;

use ferrobridge_term::client::Client;
use ferrobridge_term::config::WireVersion;
use ferrobridge_term::error::{Error, UpstreamError};
use ferrobridge_term::outcome::{
    ExpandOutcome, ExpansionContains, LookupOutcome, SubsumesOutcome, ValidateOutcome,
};
use ferrobridge_term::request::{Coded, Subsumption, Validation};
use ferrohealth_smart::config::ServerTls;
use http::StatusCode;

use super::{Absence, ENDPOINT_REFUSED, FhirTerminologyProvider, TerminologyServerConfig};
// NOTE: our own design (#5774), a request keeps no connection while the server answers.
use crate::db::acquire::handoff;
use crate::error::{ErrorChain, INTERNAL_MESSAGE, ServiceError};

/// The `tx-issue-type` code for "the code system is not known to the
/// server" (<https://build.fhir.org/ig/HL7/fhir-tools-ig/CodeSystem-tx-issue-type.html>).
const TX_ISSUE_NOT_FOUND: &str = "not-found";

/// The `tx-issue-type` code for "the code is not in the code system".
const TX_ISSUE_INVALID_CODE: &str = "invalid-code";

/// Builds the client of the server `cfg` names, over `ferrohealth-smart`'s
/// outbound client of `[terminology.endpoint]`: its HTTP client, its
/// credential and its `retry`.
pub(super) fn connect(cfg: &TerminologyServerConfig) -> Result<Client, ServiceError> {
    Client::from_endpoint(
        &cfg.endpoint,
        "terminology.endpoint",
        &ServerTls,
        WireVersion::R4B,
    )
    .map_err(|e| match e {
        Error::Endpoint { .. } => ServiceError::fault_caused(ENDPOINT_REFUSED, e),
        other => ServiceError::fault_caused("building the terminology client failed", other),
    })
}

/// Why a refusal says the asked-about thing is unknown, from the
/// `tx-issue-type` coding of its `OperationOutcome` or a `404`/`410`.
///
/// The coding is the HL7 terminology-service vocabulary
/// (<https://build.fhir.org/ig/HL7/fhir-tools-ig/CodeSystem-tx-issue-type.html>);
/// the status alone cannot be read, because servers differ on it (`FerroTERM`
/// answers an unknown code with `400`, an unknown system with `404`).
fn absence(upstream: &UpstreamError) -> Option<Absence> {
    if upstream.has_tx_issue(TX_ISSUE_NOT_FOUND) {
        Some(Absence::UnknownSystem)
    } else if upstream.has_tx_issue(TX_ISSUE_INVALID_CODE) {
        Some(Absence::UnknownCode)
    } else if upstream.status() == StatusCode::NOT_FOUND || upstream.status() == StatusCode::GONE {
        Some(Absence::Unclassified)
    } else {
        None
    }
}

/// The question whether the value set at `value_set_url` holds `code` of `system`.
fn question(value_set_url: &str, system: &str, code: &str) -> Validation {
    let coded = Coded::Code {
        system: system.to_owned(),
        code: code.to_owned(),
        version: None,
        display: None,
    };
    Validation::new(value_set_url, coded)
}

impl FhirTerminologyProvider {
    /// The classified absence a failed call states, or the fault it is.
    pub(super) fn absence_or_fault(
        &self,
        operation: &str,
        error: &Error,
    ) -> Result<Absence, ServiceError> {
        match error {
            Error::Token { .. } | Error::Renewal { .. } => Err(self.token_failure(error)),
            Error::Refused { upstream, .. }
            | Error::ServerFailure { upstream, .. }
            | Error::Unauthorized { upstream, .. } => absence(upstream)
                .ok_or_else(|| self.provider_fault(operation, &ErrorChain::new(error))),
            _ => Err(self.provider_fault(operation, &ErrorChain::new(error))),
        }
    }

    /// The refusal of a request whose bearer token could not be obtained:
    /// the operator detail (the server and the authorization server's own
    /// error) goes to the trace record, the wire body stays the curated 500
    /// message, so a client cannot read the credential configuration out of
    /// a response. No openEHR spec governs 500 body content — our own design.
    fn token_failure(&self, error: &Error) -> ServiceError {
        tracing::error!(
            server = %self.endpoint,
            error = %ErrorChain::new(error),
            "terminology oauth2 client-credentials grant failed → 500"
        );
        ServiceError::fault(INTERNAL_MESSAGE)
    }

    /// `CodeSystem/$lookup`: the concept's display, or why it is absent.
    pub(super) async fn lookup(
        &self,
        system: &str,
        code: &str,
    ) -> Result<Result<String, Absence>, ServiceError> {
        match handoff(self.wire.lookup(system, code, None)).await {
            Ok(LookupOutcome::Found { display, .. }) => Ok(Ok(display)),
            Ok(LookupOutcome::NotFound { outcome }) => {
                Ok(Err(absence(&outcome).unwrap_or(Absence::Unclassified)))
            }
            Ok(_) => Err(self.provider_fault(
                ferrobridge_term::LOOKUP,
                &format_args!("an outcome this client does not know"),
            )),
            Err(e) => self.absence_or_fault(ferrobridge_term::LOOKUP, &e).map(Err),
        }
    }

    /// `ValueSet/$validate-code`: membership, or why the value set is
    /// absent.
    pub(super) async fn validate(
        &self,
        value_set_url: &str,
        system: &str,
        code: &str,
    ) -> Result<Result<bool, Absence>, ServiceError> {
        let validation = question(value_set_url, system, code);
        let answer = handoff(self.wire.validate(&validation)).await;
        self.membership_of(answer)
    }

    /// What a `$validate-code` answer says of the membership.
    fn membership_of(
        &self,
        answer: Result<ValidateOutcome, Error>,
    ) -> Result<Result<bool, Absence>, ServiceError> {
        match answer {
            Ok(ValidateOutcome::Valid { .. }) => Ok(Ok(true)),
            Ok(ValidateOutcome::Invalid { .. }) => Ok(Ok(false)),
            Ok(_) => Err(self.provider_fault(
                ferrobridge_term::VALIDATE_CODE,
                &format_args!("an outcome this client does not know"),
            )),
            Err(e) => self
                .absence_or_fault(ferrobridge_term::VALIDATE_CODE, &e)
                .map(Err),
        }
    }

    /// [`Self::validate`], with a `false` the server gives for a code system or
    /// value set it does not know read as that absence.
    ///
    /// The `tx-issue-type` code `not-found` is "a code system or value set that was
    /// not found validating the code(s)"
    /// (<https://build.fhir.org/ig/FHIR/fhir-tools-ig/CodeSystem-tx-issue-type.html>),
    /// so such a `false` says nothing of the code. The parameters
    /// `x-unknown-system` and `x-caused-by-unknown-system` name the system the server
    /// lacks (<https://hl7.org/fhir/uv/tx-ecosystem/requirements.html>). A plain R4
    /// server has neither, so its bare `false` reads as a verdict on the code.
    pub(super) async fn judge(
        &self,
        value_set_url: &str,
        system: &str,
        code: &str,
    ) -> Result<Result<bool, Absence>, ServiceError> {
        let asked = question(value_set_url, system, code);
        match handoff(self.wire.validate(&asked)).await {
            Ok(ValidateOutcome::Invalid {
                outcome, details, ..
            }) if outcome
                .as_ref()
                .is_some_and(|outcome| outcome.has_tx_issue(TX_ISSUE_NOT_FOUND))
                || !details.unknown_systems.is_empty()
                || !details.caused_by_unknown_systems.is_empty() =>
            {
                Ok(Err(Absence::UnknownSystem))
            }
            answer => self.membership_of(answer),
        }
    }

    /// `CodeSystem/$subsumes`: whether `code_a` strictly subsumes
    /// `code_b`, or why the code system is absent.
    pub(super) async fn strictly_subsumes(
        &self,
        system: &str,
        code_a: &str,
        code_b: &str,
    ) -> Result<Result<bool, Absence>, ServiceError> {
        let asked = Subsumption::new(system, code_a, code_b);
        match handoff(self.wire.subsumes(&asked)).await {
            Ok(outcome) => Ok(Ok(outcome == SubsumesOutcome::Subsumes)),
            Err(e) => self
                .absence_or_fault(ferrobridge_term::SUBSUMES, &e)
                .map(Err),
        }
    }

    /// `ValueSet/$expand`: the codes of the expansion, or why the value set is absent.
    pub(super) async fn expand(
        &self,
        value_set_url: &str,
    ) -> Result<Result<BTreeSet<String>, Absence>, ServiceError> {
        let asked = ferrobridge_term::request::Expansion::new(value_set_url);
        match handoff(self.wire.expand(&asked)).await {
            Ok(ExpandOutcome::Expanded(expanded)) => {
                let mut codes = BTreeSet::new();
                collect(&expanded.contains, &mut codes);
                Ok(Ok(codes))
            }
            Ok(ExpandOutcome::NotFound { outcome }) => {
                Ok(Err(absence(&outcome).unwrap_or(Absence::Unclassified)))
            }
            Ok(_) => Err(self.provider_fault(
                ferrobridge_term::EXPAND,
                &format_args!("an outcome this client does not know"),
            )),
            Err(e) => self.absence_or_fault(ferrobridge_term::EXPAND, &e).map(Err),
        }
    }

    /// `CodeSystem?url=<system>&_summary=count`: how many code systems the
    /// server holds under `system`.
    pub(super) async fn code_system_count(&self, system: &str) -> Result<u32, ServiceError> {
        let counted = handoff(self.wire.code_system_count(system)).await;
        counted.map_err(|e| {
            self.provider_fault(ferrobridge_term::CODE_SYSTEM_SEARCH, &ErrorChain::new(&e))
        })
    }
}

/// Collects the codes of `members` and of every member below them.
///
/// An abstract member is one too: FHIR R4 `ValueSet.expansion.contains.abstract`
/// "should not be understood to exclude its use for searching".
pub(super) fn collect(members: &[ExpansionContains], codes: &mut BTreeSet<String>) {
    for member in members {
        codes.extend(member.code.clone());
        collect(&member.contains, codes);
    }
}
