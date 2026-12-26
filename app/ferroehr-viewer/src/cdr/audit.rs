// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail's read: a page of the CDR's audit records.
//!
//! The read is the IHE retrieval of audit records (ITI-81, `RESTful ATNA`),
//! `GET {root}fhir/r4/AuditEvent`, a FHIR R4 search answered with a
//! `searchset` Bundle of IHE `BALP` `AuditEvent`s.
//!
//! The documents are typed over the elements the trail and one record's
//! page read. The patient
//! entity names the subject by its identifier, which can be a national one,
//! so its value is held as a [`Secret`] and leaves this module only as the
//! body of a search.

use std::fmt;

use ferrohealth_secret::secret::Secret;
use http::{HeaderValue, Method, StatusCode};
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
    /// Only the records about this patient.
    pub patient: Option<PatientId>,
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
            pairs.push(format!("agent={}", searched(principal)));
        }
        if let Some(patient) = &self.patient {
            // NOTE: FHIR R4 search §3.1.1.4.10: `[system]|[code]`, and `|[code]` for an identifier
            // that has no system.
            let system = patient.namespace.as_deref().filter(|name| is_system(name));
            pairs.push(format!(
                "patient.identifier={}%7C{}",
                system.map_or_default(searched),
                searched(patient.value.expose())
            ));
        }
        pairs.push(format!("_count={}", self.count));
        pairs.push(format!("_offset={}", self.offset));
        pairs.push(String::from("_total=accurate"));
        pairs.join("&")
    }
}

/// `value` as one value of a search parameter, percent-encoded.
fn searched(value: &str) -> String {
    // NOTE: FHIR R4 search, Escaping Search Parameters: a backslash escapes `$`, `,`, `|` and itself in a value.
    let escaped = value.chars().fold(String::new(), |mut text, character| {
        if matches!(character, '\\' | ',' | '$' | '|') {
            text.push('\\');
        }
        text.push(character);
        text
    });
    url::form_urlencoded::byte_serialize(escaped.as_bytes()).collect()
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
    /// `AuditEvent.outcomeDesc`.
    pub outcome_desc: Option<String>,
    /// `AuditEvent.agent`.
    #[serde(default)]
    pub agent: Vec<Agent>,
    /// `AuditEvent.source`.
    pub source: Option<Source>,
    /// `AuditEvent.entity`.
    #[serde(default)]
    pub entity: Vec<Entity>,
}

/// An `AuditEvent.source`, its observer alone.
#[derive(Debug, Deserialize)]
pub struct Source {
    /// The system that recorded the event.
    pub observer: Option<Who>,
}

/// A FHIR `Coding`.
#[derive(Debug, Clone, Deserialize)]
pub struct Coding {
    /// `Coding.code`.
    pub code: Option<String>,
    /// `Coding.display`.
    pub display: Option<String>,
}

/// A FHIR `CodeableConcept`, its codings alone.
#[derive(Debug, Deserialize)]
pub struct Concept {
    /// `CodeableConcept.coding`.
    #[serde(default)]
    pub coding: Vec<Coding>,
}

/// An agent's `network`, its address alone.
#[derive(Debug, Deserialize)]
pub struct Network {
    /// `network.address`, a machine name or an IP address.
    pub address: Option<String>,
}

/// An `AuditEvent.agent`.
#[derive(Debug, Deserialize)]
pub struct Agent {
    /// Whether the agent asked for the access.
    #[serde(default)]
    pub requestor: bool,
    /// `agent.type`, how the agent took part.
    #[serde(rename = "type")]
    pub kind: Option<Concept>,
    /// Who the agent is.
    pub who: Option<Who>,
    /// `agent.network`.
    pub network: Option<Network>,
}

/// An agent's `who` or a source's `observer`: a reference by a display, an
/// identifier or both.
#[derive(Debug, Deserialize)]
pub struct Who {
    /// `Reference.display`.
    pub display: Option<String>,
    /// `Reference.identifier`.
    pub identifier: Option<Named>,
}

impl Who {
    /// The name the record gives: the display, else the identifier's value.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.display.as_deref().or_else(|| {
            self.identifier
                .as_ref()
                .and_then(|identifier| identifier.value.as_deref())
        })
    }
}

/// The identifier of a user, a client or a system, its value alone.
#[derive(Debug, Deserialize)]
pub struct Named {
    /// `Identifier.value`.
    pub value: Option<String>,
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
    /// `entity.name`.
    pub name: Option<String>,
    /// `entity.detail`.
    #[serde(default)]
    pub detail: Vec<Detail>,
}

/// An entity's `detail`, a named text.
#[derive(Deserialize)]
pub struct Detail {
    /// `detail.type`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// `detail.valueString`; `None` for a detail of another type.
    #[serde(rename = "valueString")]
    pub text: Option<String>,
}

impl fmt::Debug for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Detail")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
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
    /// `Identifier.system`, a URI.
    pub system: Option<String>,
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

/// The `detail` of the patient entity that holds the namespace of the
/// subject id when the namespace is no URI (`ihe-atna`, `PATIENT_NAMESPACE`).
const NAMESPACE: &str = "namespace";

/// Whether an audit record holds `namespace` as the `Identifier.system` of
/// its patient, which is a URI; it keeps any other in a [`Detail`].
#[must_use]
pub fn is_system(namespace: &str) -> bool {
    url::Url::parse(namespace).is_ok()
}

/// The patient a record names: a subject id and the namespace that issued it,
/// which only together name one patient.
#[derive(Clone, PartialEq, Eq)]
pub struct PatientId {
    /// The subject id.
    pub value: Secret,
    /// The namespace, `None` when the record says none.
    pub namespace: Option<String>,
}

impl fmt::Debug for PatientId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PatientId")
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

/// The code IHE BALP types the entity with that holds the request id
/// (`BasicAuditEntityType`).
const REQUEST_ID: &str = "XrequestId";

impl Entity {
    /// Whether the entity is the patient (IHE BALP: type `1`, role `1`).
    #[must_use]
    pub fn is_patient(&self) -> bool {
        self.kind.as_ref().and_then(|kind| kind.code.as_deref()) == Some(PERSON)
            && self.role.as_ref().and_then(|role| role.code.as_deref()) == Some(PATIENT)
    }

    /// Whether the entity holds the request id.
    #[must_use]
    pub fn is_request(&self) -> bool {
        self.kind.as_ref().and_then(|kind| kind.code.as_deref()) == Some(REQUEST_ID)
    }

    /// The value of the identifier the entity is named by.
    #[must_use]
    pub fn value(&self) -> Option<&Secret> {
        self.what.as_ref()?.identifier.as_ref()?.value.as_ref()
    }
}

impl AuditBundle {
    /// Whether a record of the page names the subject id of `patient` in
    /// another namespace that is no URI, and so another patient: a search
    /// tells apart only the namespaces that are one ([`is_system`]).
    #[must_use]
    pub fn names_another(&self, patient: &PatientId) -> bool {
        self.entry
            .iter()
            .filter_map(|entry| entry.resource.as_ref())
            .filter_map(AuditEvent::patient)
            .any(|named| {
                named.value.expose() == patient.value.expose()
                    && named.namespace != patient.namespace
                    && named
                        .namespace
                        .as_deref()
                        .is_none_or(|name| !is_system(name))
            })
    }
}

impl AuditEvent {
    /// The patient the record names (IHE BALP: the patient entity).
    #[must_use]
    pub fn patient(&self) -> Option<PatientId> {
        let entity = self.entity.iter().find(|entity| entity.is_patient())?;
        let identifier = entity.what.as_ref()?.identifier.as_ref()?;
        let detail = || {
            entity
                .detail
                .iter()
                .find(|detail| detail.kind.as_deref() == Some(NAMESPACE))
                .and_then(|detail| detail.text.clone())
        };
        Some(PatientId {
            value: identifier.value.clone()?,
            namespace: identifier.system.clone().or_else(detail),
        })
    }

    /// The requestor's name (IHE BALP: the agent with `requestor` true).
    #[must_use]
    pub fn principal(&self) -> Option<&str> {
        self.agent
            .iter()
            .filter(|agent| agent.requestor)
            .find_map(|agent| agent.who.as_ref().and_then(Who::name))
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

    /// The ITI-81 search `query` asks for (`GET {root}fhir/r4/AuditEvent`),
    /// or FHIR R4's search by `POST` for one patient
    /// (`POST {root}fhir/r4/AuditEvent/_search`).
    async fn audit_search(
        &self,
        credential: &Credential,
        query: &AuditQuery,
    ) -> Result<Answer, CdrError> {
        let mut request = if query.patient.is_some() {
            // NOTE: FHIR R4 http.html, search: the parameters of a `POST` are its form body, so the
            // patient's identifier stands in no request line a proxy or a log keeps.
            let mut request = Request::new(Method::POST, String::from("/AuditEvent/_search"));
            request.raw_body(
                query.query_string(),
                Some(HeaderValue::from_static(
                    "application/x-www-form-urlencoded",
                )),
            );
            request
        } else {
            let mut request = Request::new(Method::GET, String::from("/AuditEvent"));
            request.raw_query(&query.query_string());
            request
        };
        request
            .header("Accept", FHIR_JSON)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.fhir, request, credential, StatusCode::OK)
            .await
    }
}

#[cfg(test)]
mod tests {
    use ferrohealth_secret::secret::Secret;
    use jiff::Timestamp;

    use super::{Action, AuditQuery, PatientId};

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
            patient: None,
            offset: 20,
            count: 10,
        };
        assert_eq!(
            query.query_string(),
            "date=ge2026-12-17T23:00:00Z&date=lt2026-12-18T23:00:00Z&_count=10&_offset=20&_total=accurate"
        );
    }

    #[test]
    fn a_patient_is_searched_by_id_and_namespace_and_never_in_a_debug_text() {
        let of = |namespace: &str| AuditQuery {
            from: at("2026-12-18T00:00:00Z"),
            to: at("2026-12-19T00:00:00Z"),
            failures: false,
            action: None,
            principal: None,
            patient: Some(PatientId {
                value: Secret::new("SYN 1,2"),
                namespace: Some(namespace.to_owned()),
            }),
            offset: 0,
            count: 25,
        };
        for (namespace, token) in [
            ("urn:oid:2.999.7.1", "urn%3Aoid%3A2.999.7.1%7CSYN+1%5C%2C2"),
            ("example.mrn", "%7CSYN+1%5C%2C2"),
        ] {
            let query = of(namespace);
            let sent = query.query_string();
            assert!(
                sent.contains(&format!("&patient.identifier={token}&")),
                "{namespace}: {sent}"
            );
            assert!(!format!("{query:?}").contains("SYN"));
        }
    }

    #[test]
    fn the_filters_ask_for_every_outcome_but_success_and_one_action() {
        let query = AuditQuery {
            from: at("2026-12-31T00:00:00Z"),
            to: at("2027-01-01T00:00:00Z"),
            failures: true,
            action: Some(Action::Read),
            principal: None,
            patient: None,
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
            patient: None,
            offset: 0,
            count: 10,
        };
        assert_eq!(
            query.query_string(),
            "date=ge2026-12-31T00:00:00Z&date=lt2027-01-01T00:00:00Z&agent=lab%5C%2C+interface&_count=10&_offset=0&_total=accurate"
        );
    }
}
