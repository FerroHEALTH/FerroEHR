// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail's read: a page of the CDR's audit records.
//!
//! The read is the IHE retrieval of audit records (ITI-81, `RESTful ATNA`),
//! `GET {root}fhir/r4/AuditEvent`, a FHIR R4 search answered with a
//! `searchset` Bundle of IHE `BALP` `AuditEvent`s.
//!
//! The documents are typed over the elements the trail reads. The patient
//! entity names the subject by its identifier, which can be a national one,
//! so its value is held as a [`Secret`] and leaves this module only as the
//! body of a patient list search.

use std::fmt;

use ferrohealth_secret::secret::Secret;
use http::{Method, StatusCode};
use jiff::Timestamp;
use openehr_its::rest::client::{Answer, ClientError, Request};
use serde::Deserialize;

use crate::cdr::{Cdr, CdrError, Credential};

/// The media type of a FHIR R4 JSON document (FHIR R4 `http.html`, "Content
/// Types and encodings").
pub const FHIR_JSON: &str = "application/fhir+json";

/// An `AuditEvent.outcome` (FHIR R4 `valueset-audit-event-outcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
pub enum Outcome {
    /// `0`, success.
    #[serde(rename = "0")]
    Success,
    /// `4`, minor failure.
    #[serde(rename = "4")]
    MinorFailure,
    /// `8`, serious failure.
    #[serde(rename = "8")]
    SeriousFailure,
    /// `12`, major failure.
    #[serde(rename = "12")]
    MajorFailure,
}

/// An `AuditEvent.action` (FHIR R4 `valueset-audit-event-action`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
pub enum Action {
    /// `C`, create.
    #[serde(rename = "C")]
    Create,
    /// `R`, read.
    #[serde(rename = "R")]
    Read,
    /// `U`, update.
    #[serde(rename = "U")]
    Update,
    /// `D`, delete.
    #[serde(rename = "D")]
    Delete,
    /// `E`, execute.
    #[serde(rename = "E")]
    Execute,
}

impl Action {
    /// The code the search's `action` parameter takes.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Create => "C",
            Self::Read => "R",
            Self::Update => "U",
            Self::Delete => "D",
            Self::Execute => "E",
        }
    }
}

/// What a page of the trail asks the CDR for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditQuery {
    /// The first instant of the window, included.
    pub from: Timestamp,
    /// The instant the window ends at, left out.
    pub to: Timestamp,
    /// Only the records that did not succeed.
    pub failures: bool,
    /// Only the records of this action.
    pub action: Option<Action>,
    /// Only the records of this authenticated principal.
    pub principal: Option<String>,
    /// The records of the day before the page.
    pub offset: u32,
    /// The most records the page holds.
    pub count: u16,
}

impl AuditQuery {
    /// The search's query string (ITI-81 §3.81.4.1.2.1 and FHIR
    /// R4 search): the window as a `ge` and `lt` pair of `date`, the filters,
    /// the page and an accurate total.
    #[must_use]
    pub fn query_string(&self) -> String {
        let mut pairs = vec![
            format!("date=ge{}", self.from),
            format!("date=lt{}", self.to),
        ];
        if self.failures {
            // NOTE: FHIR R4 search §3.1.1.5.5, a comma joins the values a parameter matches any of.
            pairs.push(String::from("outcome=4,8,12"));
        }
        if let Some(action) = self.action {
            pairs.push(format!("action={}", action.code()));
        }
        if let Some(principal) = &self.principal {
            // NOTE: FHIR R4 search, Escaping Search Parameters: a backslash escapes `$`, `,`, `|` and itself in a value.
            let escaped = principal
                .chars()
                .fold(String::new(), |mut text, character| {
                    if matches!(character, '\\' | ',' | '$' | '|') {
                        text.push('\\');
                    }
                    text.push(character);
                    text
                });
            let encoded: String =
                url::form_urlencoded::byte_serialize(escaped.as_bytes()).collect();
            pairs.push(format!("agent={encoded}"));
        }
        pairs.push(format!("_count={}", self.count));
        pairs.push(format!("_offset={}", self.offset));
        pairs.push(String::from("_total=accurate"));
        pairs.join("&")
    }
}

/// A FHIR R4 `searchset` Bundle of audit records, typed over what the trail
/// reads.
#[derive(Debug, Deserialize)]
pub struct AuditBundle {
    /// The records the search matched, the page aside.
    pub total: Option<u64>,
    /// The page.
    #[serde(default)]
    pub entry: Vec<Entry>,
}

/// One entry of the Bundle.
#[derive(Debug, Deserialize)]
pub struct Entry {
    /// The record; `None` on an entry that is no `AuditEvent`.
    pub resource: Option<AuditEvent>,
}

/// One IHE BALP `AuditEvent`, typed over what the trail reads.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    /// `AuditEvent.id`.
    pub id: Option<String>,
    /// `AuditEvent.recorded`, an instant.
    pub recorded: String,
    /// `AuditEvent.type`.
    #[serde(rename = "type")]
    pub kind: Coding,
    /// `AuditEvent.subtype`.
    #[serde(default)]
    pub subtype: Vec<Coding>,
    /// `AuditEvent.action`.
    pub action: Option<Action>,
    /// `AuditEvent.outcome`.
    pub outcome: Option<Outcome>,
    /// `AuditEvent.agent`.
    #[serde(default)]
    pub agent: Vec<Agent>,
    /// `AuditEvent.entity`.
    #[serde(default)]
    pub entity: Vec<Entity>,
}

/// A FHIR `Coding`, its code alone.
#[derive(Debug, Deserialize)]
pub struct Coding {
    /// `Coding.code`.
    pub code: Option<String>,
}

/// An `AuditEvent.agent`.
#[derive(Debug, Deserialize)]
pub struct Agent {
    /// Whether the agent asked for the access.
    #[serde(default)]
    pub requestor: bool,
    /// Who the agent is.
    pub who: Option<Who>,
}

/// An agent's `who` reference, its display alone.
#[derive(Debug, Deserialize)]
pub struct Who {
    /// `Reference.display`.
    pub display: Option<String>,
}

/// An `AuditEvent.entity`.
#[derive(Debug, Deserialize)]
pub struct Entity {
    /// `entity.type`.
    #[serde(rename = "type")]
    pub kind: Option<Coding>,
    /// `entity.role`.
    pub role: Option<Coding>,
    /// `entity.what`.
    pub what: Option<What>,
}

/// An entity's `what` reference, its identifier alone.
#[derive(Debug, Deserialize)]
pub struct What {
    /// `Reference.identifier`.
    pub identifier: Option<Identifier>,
}

/// An `Identifier`, its value held as a secret.
#[derive(Deserialize)]
pub struct Identifier {
    /// `Identifier.value`.
    pub value: Option<Secret>,
}

impl fmt::Debug for Identifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identifier").finish_non_exhaustive()
    }
}

/// The `audit-entity-type` code of a person (FHIR R4 `AuditEvent.entity.type`).
const PERSON: &str = "1";

/// The `object-role` code of a patient (FHIR R4 `AuditEvent.entity.role`).
const PATIENT: &str = "1";

impl AuditEvent {
    /// The identifier of the patient entity (IHE BALP: type `1`, role `1`),
    /// when the record names one.
    #[must_use]
    pub fn patient(&self) -> Option<&Secret> {
        self.entity
            .iter()
            .find(|entity| {
                entity.kind.as_ref().and_then(|kind| kind.code.as_deref()) == Some(PERSON)
                    && entity.role.as_ref().and_then(|role| role.code.as_deref()) == Some(PATIENT)
            })
            .and_then(|entity| entity.what.as_ref())
            .and_then(|what| what.identifier.as_ref())
            .and_then(|identifier| identifier.value.as_ref())
    }

    /// The requestor's display (IHE BALP: the agent with `requestor` true).
    #[must_use]
    pub fn principal(&self) -> Option<&str> {
        self.agent
            .iter()
            .filter(|agent| agent.requestor)
            .find_map(|agent| agent.who.as_ref().and_then(|who| who.display.as_deref()))
    }

    /// The operation the record names: the last subtype's code, the ITS-REST
    /// operation id on a REST record.
    #[must_use]
    pub fn operation(&self) -> Option<&str> {
        self.subtype
            .last()
            .and_then(|coding| coding.code.as_deref())
    }
}

impl Cdr {
    /// Reads a page of the audit trail `query` asks for
    /// (`GET {root}fhir/r4/AuditEvent`, ITI-81).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `403` of a
    /// user without the CDR's admin role and the `404` of a CDR that keeps
    /// no audit records among them, and the errors of the call.
    pub async fn audit_events(
        &self,
        credential: &Credential,
        query: &AuditQuery,
    ) -> Result<AuditBundle, CdrError> {
        let answer = self.audit_search(credential, query).await?;
        answer.json().map_err(|source| CdrError::Call { source })
    }

    /// The searchset Bundle `query` selects, as the bytes the CDR answered,
    /// for a download that adds nothing to them.
    ///
    /// # Errors
    /// The errors of [`Cdr::audit_events`] but the decoding.
    pub async fn audit_export(
        &self,
        credential: &Credential,
        query: &AuditQuery,
    ) -> Result<Vec<u8>, CdrError> {
        Ok(self.audit_search(credential, query).await?.body().to_vec())
    }

    /// The ITI-81 search `query` asks for (`GET {root}fhir/r4/AuditEvent`).
    async fn audit_search(
        &self,
        credential: &Credential,
        query: &AuditQuery,
    ) -> Result<Answer, CdrError> {
        let mut request = Request::new(Method::GET, String::from("/AuditEvent"));
        request.raw_query(&query.query_string());
        request
            .header("Accept", FHIR_JSON)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.fhir, request, credential, StatusCode::OK)
            .await
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::{Action, AuditQuery};

    fn at(instant: &str) -> Timestamp {
        instant.parse().expect("an instant")
    }

    #[test]
    fn a_window_is_a_ge_and_lt_pair_with_the_page_and_an_accurate_total() {
        let query = AuditQuery {
            from: at("2026-12-17T23:00:00Z"),
            to: at("2026-12-18T23:00:00Z"),
            failures: false,
            action: None,
            principal: None,
            offset: 20,
            count: 10,
        };
        assert_eq!(
            query.query_string(),
            "date=ge2026-12-17T23:00:00Z&date=lt2026-12-18T23:00:00Z&_count=10&_offset=20&_total=accurate"
        );
    }

    #[test]
    fn the_filters_ask_for_every_outcome_but_success_and_one_action() {
        let query = AuditQuery {
            from: at("2026-12-31T00:00:00Z"),
            to: at("2027-01-01T00:00:00Z"),
            failures: true,
            action: Some(Action::Read),
            principal: None,
            offset: 0,
            count: 10,
        };
        assert_eq!(
            query.query_string(),
            "date=ge2026-12-31T00:00:00Z&date=lt2027-01-01T00:00:00Z&outcome=4,8,12&action=R&_count=10&_offset=0&_total=accurate"
        );
    }

    #[test]
    fn a_principal_is_one_agent_value_escaped_and_encoded() {
        let query = AuditQuery {
            from: at("2026-12-31T00:00:00Z"),
            to: at("2027-01-01T00:00:00Z"),
            failures: false,
            action: None,
            principal: Some(String::from("lab, interface")),
            offset: 0,
            count: 10,
        };
        assert_eq!(
            query.query_string(),
            "date=ge2026-12-31T00:00:00Z&date=lt2027-01-01T00:00:00Z&agent=lab%5C%2C+interface&_count=10&_offset=0&_total=accurate"
        );
    }
}
