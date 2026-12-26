// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! [`FhirTerminologyProvider`], the terminology calls answered against the one
//! FHIR R4B terminology server through the published `ferrobridge-term` client.
//!
//! The one terminology server (`[terminology]`) answers for every terminology
//! the in-process `openehr-term` bundle (`super::bundle`) does not carry. BASE
//! `architecture_overview/master12-terminology.adoc` models this backend as an
//! external "terminology query server"; the calls, the client and the server
//! it points at are our own design. `ferrobridge-term` owns the HTTP exchange
//! and the FHIR decoding over the generated `fhir-types` operation contracts
//! (<https://docs.rs/ferrobridge-term/0.1.130>); this module owns the status
//! mapping (the `fhir` cargo feature; a slim build refuses a configured server
//! at boot).
//!
//! # Call → FHIR operation mapping
//!
//! | call | FHIR R4B operation |
//! |---|---|
//! | `membership` / `value_set_validate` | `ValueSet/$validate-code` |
//! | `get_value_set` | `ValueSet/$expand` |
//! | `subsumes` | `CodeSystem/$subsumes` (outcome `subsumes`) |
//! | `term_existence` / `display` | `CodeSystem/$lookup` |
//!
//! A `ValueSet/$expand` may nest members under `contains`; every member with a
//! code is of the value set, whatever its depth.
//!
//! NOTE: a value set, terminology or code the server does not know (HTTP `404`,
//! or `$validate-code result=false`) is an unknown-entity refusal
//! ([`ServiceError::NotFound`]) and a transport fault is a curated
//! [`ServiceError::Fault`]; the fail-open choice belongs to the caller
//! ([`config::TerminologyServerConfig::on_error`](super::config::TerminologyServerConfig::on_error)).

use crate::error::refusal::Missing;
use crate::error::{INTERNAL_MESSAGE, ServiceError};

use super::config::TerminologyServerConfig;

/// The refusal of the client-credentials grant, naming the configuration key
/// it sits under.
#[cfg(feature = "fhir")]
const ENDPOINT_REFUSED: &str = "terminology.endpoint is refused";

/// The `ferrobridge-term` client of the one server.
#[cfg(feature = "fhir")]
type Wire = ferrobridge_term::client::Client;

/// A slim build holds no client: [`FhirTerminologyProvider::new`] refuses a
/// configured server, so no provider value exists.
#[cfg(not(feature = "fhir"))]
#[derive(Debug, Clone)]
enum Wire {}

/// A FHIR R4B terminology-server client answering the terminology
/// lookup/validation calls against the one configured
/// server.
#[derive(Debug, Clone)]
pub struct FhirTerminologyProvider {
    /// The client of the server, carrying the timeout and the credentials.
    wire: Wire,
    /// The base URL with any userinfo masked, the server's name on the trace
    /// record.
    endpoint: String,
    /// Whether a binding this server cannot resolve refuses the composition
    /// ([`TerminologyServerConfig::on_error`]).
    fail_on_error: bool,
}

/// Why an operation answered "not found", read from its `OperationOutcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(feature = "fhir"),
    expect(
        dead_code,
        reason = "a slim build sends no request, so nothing is absent"
    )
)]
enum Absence {
    /// The server does not serve the code system asked about (`not-found`).
    UnknownSystem,
    /// The code system is served and the code is not in it (`invalid-code`).
    UnknownCode,
    /// A `404`/`410` with no classifying issue: the resource is unknown, and
    /// whether that is the system or the code is not stated.
    Unclassified,
}

/// The three answers to "does this code exist in this code system": the
/// distinction VETDF turns on (a terminology the server does not serve is a
/// warning, not a refusal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermExistence {
    /// The server serves the code system and knows the code.
    Exists,
    /// The server serves the code system and the code is not in it.
    Absent,
    /// No verification was possible; the reason, for the operator's log.
    Unverifiable(&'static str),
}

/// Whether a code is in a value set: the server's verdict, or that it gave none.
///
/// A code the server judged and refused is wrong, and a code nobody could judge
/// is unchecked. The two are never the same: only the second is what
/// `[terminology] on_error` decides about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
    /// The value set holds the code.
    Member,
    /// The value set does not hold the code, or its code system does not know it.
    NotMember,
    /// No verdict, and why.
    Unchecked(Unchecked),
}

/// Why nobody could say whether a code is in its value set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unchecked {
    /// The server did not answer, or answered with a fault.
    Unreachable,
    /// The server does not know the value set or the code's terminology; the
    /// answer does not say which.
    UnknownToServer,
}

impl Unchecked {
    /// The reason as one token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::UnknownToServer => "unknown-to-server",
        }
    }
}

impl FhirTerminologyProvider {
    /// Build the client from `[terminology]`, with the
    /// client-credentials token source attached when `oauth` is set.
    ///
    /// # Errors
    ///
    /// A [`ServiceError::Fault`] if the URL is empty (after trimming) or not a
    /// URL, the `oauth` grant is incomplete or refused by the token client, or
    /// the HTTP client cannot be built (e.g. TLS backend init failure).
    #[cfg_attr(
        not(feature = "fhir"),
        expect(
            unused_variables,
            reason = "a slim build refuses the server before reading its configuration"
        )
    )]
    pub fn new(cfg: &TerminologyServerConfig) -> Result<Self, ServiceError> {
        // A slim build carries no FHIR client, so a configured server is
        // refused loudly rather than silently ignored.
        #[cfg(not(feature = "fhir"))]
        return Err(ServiceError::fault(
            "[terminology] is configured, but this binary was built without the `fhir` cargo \
             feature (the in-process bundle remains the terminology)",
        ));
        #[cfg(feature = "fhir")]
        Ok(Self {
            wire: wire::connect(cfg)?,
            endpoint: cfg.masked_url(),
            fail_on_error: cfg.refuses_on_error(),
        })
    }

    /// Whether a binding this server cannot resolve refuses the composition
    /// (fail-closed) or is tolerated (fail-open), the deployment posture of
    /// register AMB-172.
    #[must_use]
    pub fn fail_on_error(&self) -> bool {
        self.fail_on_error
    }

    /// Whether `code` exists in the code system `system`, as three answers
    /// rather than two: exists, is absent from a system the server serves, or
    /// could not be verified because the server does not serve the system (or
    /// could not say). The ADL2 VETDF check needs the third answer, because an
    /// inaccessible terminology is a warning there and not a refusal (AM ADL2
    /// `master03-archetype_package.adoc` §Validity Rules, VETDF).
    ///
    /// Reads `CodeSystem/$lookup`. A bare `404` that names neither cause is
    /// resolved with one more question, `CodeSystem?url=<system>&_summary=count`:
    /// a served system makes the code absent, an unserved one makes the
    /// binding unverifiable, and a server that cannot answer the question
    /// leaves it unverifiable too.
    ///
    /// # Errors
    ///
    /// Exception on a transport fault, a non-2xx status carrying no
    /// classifying `OperationOutcome` and not `404`/`410`, or a malformed body.
    pub async fn term_existence(
        &self,
        system: &str,
        code: &str,
    ) -> Result<TermExistence, ServiceError> {
        match self.lookup(system, code).await? {
            Ok(_) => Ok(TermExistence::Exists),
            Err(Absence::UnknownCode) => Ok(TermExistence::Absent),
            Err(Absence::UnknownSystem) => Ok(TermExistence::Unverifiable(
                "the terminology server does not serve the code system",
            )),
            // NOTE: AM ADL2 master03 §Validity Rules VETDF, a terminology the
            // tool cannot reach is a warning, so a failed probe is unverifiable.
            Err(Absence::Unclassified) => match self.code_system_count(system).await {
                Ok(n) if n > 0 => Ok(TermExistence::Absent),
                Ok(_) => Ok(TermExistence::Unverifiable(
                    "the terminology server does not serve the code system",
                )),
                Err(_) => Ok(TermExistence::Unverifiable(
                    "the terminology server could not say whether it serves the code system",
                )),
            },
        }
    }

    /// A `500` for an upstream-terminology fault, with the OPERATOR detail
    /// (which server, which operation, the upstream diagnostic) on the trace
    /// record and NOT on the wire.
    ///
    /// The detail here is the deployment's own configuration — the server's
    /// address and the upstream server's error — which is exactly the
    /// class of fact a client must not be able to read out of a
    /// response body, while the operator still needs it in full. The server
    /// carries no per-request diagnostic surface (`/management` mounts
    /// info/prometheus/metrics/env/loggers only), so the trace record IS the
    /// operator channel. (No openEHR spec governs the content of a `500` body
    /// — our own design/extension; the status itself is the ITS-REST overview
    /// `Requests_and_responses.md` §HTTP status codes row.)
    #[cfg_attr(
        not(feature = "fhir"),
        expect(
            dead_code,
            reason = "a slim build sends no request, so nothing can fault"
        )
    )]
    fn provider_fault(&self, operation: &str, detail: &dyn std::fmt::Display) -> ServiceError {
        tracing::error!(
            server = %self.endpoint,
            operation,
            error = %detail,
            "terminology server fault → 500"
        );
        ServiceError::fault(INTERNAL_MESSAGE)
    }

    /// An unknown terminology, term or value set (a `404`).
    ///
    /// The body carries only what the client can act on, the kind and id it
    /// asked about; which server answered is deployment configuration and goes
    /// to the trace record only.
    fn not_found(&self, what: &str, id: &str) -> ServiceError {
        tracing::debug!(server = %self.endpoint, what, id, "terminology lookup: not found");
        ServiceError::not_found(Missing::VersionedObject, format!("{what} '{id}' not found"))
    }

    /// Whether the value set `value_set_id` holds `code` of `system`, told apart
    /// from a question the server could not answer (FHIR R4B
    /// `ValueSet/$validate-code`).
    ///
    /// A fault is on the trace record already, so it is a reason here and no error.
    pub async fn membership(&self, system: &str, value_set_id: &str, code: &str) -> Membership {
        if code.is_empty() {
            return Membership::NotMember;
        }
        match self.judge(value_set_id, system, code).await {
            Ok(Ok(true)) => Membership::Member,
            Ok(Ok(false) | Err(Absence::UnknownCode)) => Membership::NotMember,
            Ok(Err(Absence::UnknownSystem | Absence::Unclassified)) => {
                Membership::Unchecked(Unchecked::UnknownToServer)
            }
            Err(_traced) => Membership::Unchecked(Unchecked::Unreachable),
        }
    }

    /// `value_set_validate` → FHIR `ValueSet/$validate-code`.
    ///
    /// `terminology_id` is passed as the FHIR `system`; `value_set_id` as the
    /// value-set `url`. A known value set with a non-member code → `Ok(false)`.
    ///
    /// # Errors
    ///
    /// Precondition on an empty `candidate_code`;
    /// `VersionedObjectDoesNotExist` on an unknown value set (`404`);
    /// exception on a transport fault or a `$validate-code` response with no
    /// `result` parameter.
    pub async fn value_set_validate(
        &self,
        terminology_id: &str,
        value_set_id: &str,
        candidate_code: &str,
    ) -> Result<bool, ServiceError> {
        if candidate_code.is_empty() {
            return Err(ServiceError::precondition(
                "candidate_code must not be empty",
            ));
        }
        self.validate(value_set_id, terminology_id, candidate_code)
            .await?
            .map_err(|_absence| self.not_found("value set", value_set_id))
    }

    /// `get_value_set` → FHIR `ValueSet/$expand`: the codes of the value set at
    /// `value_set_url`, each once and in order.
    ///
    /// # Errors
    ///
    /// `VersionedObjectDoesNotExist` when `$expand` answers `404`; exception
    /// on a transport fault / non-2xx / malformed response.
    pub async fn get_value_set(&self, value_set_url: &str) -> Result<Vec<String>, ServiceError> {
        self.expand(value_set_url)
            .await?
            .map(|codes| codes.into_iter().collect())
            .map_err(|_absence| self.not_found("value set", value_set_url))
    }

    /// `subsumes` → FHIR `CodeSystem/$subsumes` (`codeA` = `ref_code`,
    /// `codeB` = `candidate_child_code`). True iff the outcome is `subsumes`
    /// — *strict* subsumption (`equivalent` is excluded).
    ///
    /// # Errors
    ///
    /// `VersionedObjectDoesNotExist` when the server answers `404` for the
    /// terminology; exception on a transport fault or a response with no
    /// `outcome` parameter.
    pub async fn subsumes(
        &self,
        terminology_id: &str,
        ref_code: &str,
        candidate_child_code: &str,
    ) -> Result<bool, ServiceError> {
        self.strictly_subsumes(terminology_id, ref_code, candidate_child_code)
            .await?
            .map_err(|_absence| self.not_found("terminology", terminology_id))
    }

    /// The display text of `code` in the code system `system` (FHIR
    /// `CodeSystem/$lookup`).
    ///
    /// # Errors
    ///
    /// `VersionedObjectDoesNotExist` for an unknown term; exception on a
    /// transport fault / non-2xx / malformed response, a lookup answer without
    /// its `name` or `display` among them.
    pub async fn display(&self, system: &str, code: &str) -> Result<String, ServiceError> {
        self.lookup(system, code)
            .await?
            .map_err(|_absence| self.not_found("term", code))
    }
}

/// The operations on the server, each answering a value, a classified
/// [`Absence`], or a [`ServiceError`] for a fault.
#[cfg(feature = "fhir")]
mod wire;

/// A slim build holds no provider, so these are never called.
#[cfg(not(feature = "fhir"))]
impl FhirTerminologyProvider {
    /// Unreachable: no provider exists without the `fhir` feature.
    fn lookup(
        &self,
        _system: &str,
        _code: &str,
    ) -> std::future::Ready<Result<Result<String, Absence>, ServiceError>> {
        match self.wire {}
    }

    /// Unreachable: no provider exists without the `fhir` feature.
    fn validate(
        &self,
        _value_set_url: &str,
        _system: &str,
        _code: &str,
    ) -> std::future::Ready<Result<Result<bool, Absence>, ServiceError>> {
        match self.wire {}
    }

    /// Unreachable: no provider exists without the `fhir` feature.
    fn judge(
        &self,
        _value_set_url: &str,
        _system: &str,
        _code: &str,
    ) -> std::future::Ready<Result<Result<bool, Absence>, ServiceError>> {
        match self.wire {}
    }

    /// Unreachable: no provider exists without the `fhir` feature.
    fn strictly_subsumes(
        &self,
        _system: &str,
        _code_a: &str,
        _code_b: &str,
    ) -> std::future::Ready<Result<Result<bool, Absence>, ServiceError>> {
        match self.wire {}
    }

    /// Unreachable: no provider exists without the `fhir` feature.
    fn expand(
        &self,
        _value_set_url: &str,
    ) -> std::future::Ready<Result<Result<std::collections::BTreeSet<String>, Absence>, ServiceError>>
    {
        match self.wire {}
    }

    /// Unreachable: no provider exists without the `fhir` feature.
    fn code_system_count(&self, _system: &str) -> std::future::Ready<Result<u32, ServiceError>> {
        match self.wire {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_url_rejected() {
        let cfg = TerminologyServerConfig {
            endpoint: ferrohealth_smart::config::endpoint::EndpointSection {
                url: ferrohealth_secret::secret_url::SecretUrl::new("  "),
                ..ferrohealth_smart::config::endpoint::EndpointSection::default()
            },
            ..TerminologyServerConfig::default()
        };
        assert!(FhirTerminologyProvider::new(&cfg).is_err());
    }

    #[cfg(feature = "fhir")]
    mod expansion {
        use std::collections::BTreeSet;

        use ferrobridge_term::outcome::ExpansionContains;

        use super::super::wire::collect;

        /// One `expansion.contains` entry.
        fn entry(code: Option<&str>, contains: Vec<ExpansionContains>) -> ExpansionContains {
            ExpansionContains {
                system: Some("s".to_owned()),
                version: None,
                code: code.map(str::to_owned),
                display: None,
                r#abstract: None,
                inactive: None,
                designations: Vec::new(),
                contains,
            }
        }

        fn codes(members: &[ExpansionContains]) -> Vec<String> {
            let mut out = BTreeSet::new();
            collect(members, &mut out);
            out.into_iter().collect()
        }

        #[test]
        fn a_nested_member_is_of_the_value_set() {
            let nested = entry(Some("L"), vec![entry(Some("O"), Vec::new())]);
            assert_eq!(
                codes(&[entry(Some("B"), Vec::new()), nested]),
                ["B", "L", "O"]
            );
        }

        #[test]
        fn an_abstract_entry_is_a_member() {
            let mut grouper = entry(Some("_Group"), vec![entry(Some("O"), Vec::new())]);
            grouper.r#abstract = Some(true);
            assert_eq!(codes(&[grouper]), ["O", "_Group"]);
        }

        #[test]
        fn an_abstract_grouper_without_a_code_still_holds_its_members() {
            assert_eq!(
                codes(&[entry(None, vec![entry(Some("O"), Vec::new())])]),
                ["O"]
            );
        }
    }
}
