// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One audit record's props: its event, who took part, the objects it names,
//! its patient as the patient list answers it, and its stored document.
//!
//! Every text comes from the document with the patient's identifier masked,
//! so the identifier never reaches the page.

use serde::Serialize;
use uuid::Uuid;

use crate::cdr::audit::{Action, Agent, AuditEvent, Coding, Entity, Outcome, Who};
use crate::cdr::audit_record::Record;
use crate::views::patients::Subject;

/// One agent of the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Participant {
    /// Who the agent is.
    pub name: Option<String>,
    /// How the agent took part.
    pub role: Option<String>,
    /// Whether the agent asked for the access.
    pub requestor: bool,
    /// The agent's machine name or IP address.
    pub network: Option<String>,
}

impl From<&Agent> for Participant {
    fn from(agent: &Agent) -> Self {
        Self {
            name: agent.who.as_ref().and_then(Who::name).map(str::to_owned),
            role: agent
                .kind
                .as_ref()
                .and_then(|kind| kind.coding.first())
                .and_then(written),
            requestor: agent.requestor,
            network: agent
                .network
                .as_ref()
                .and_then(|network| network.address.clone()),
        }
    }
}

/// One object of the record, the patient and the request id left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Object {
    /// The object's id.
    pub id: Option<String>,
    /// What the record calls it.
    pub name: Option<String>,
    /// The part it played, else its type.
    pub kind: Option<String>,
}

impl From<&Entity> for Object {
    fn from(entity: &Entity) -> Self {
        Self {
            id: entity.value().map(|value| value.expose().to_owned()),
            name: entity.name.clone(),
            kind: entity
                .role
                .as_ref()
                .and_then(written)
                .or_else(|| entity.kind.as_ref().and_then(written)),
        }
    }
}

/// A coding as the page writes it: its display, else its code.
fn written(coding: &Coding) -> Option<String> {
    coding.display.clone().or_else(|| coding.code.clone())
}

/// One audit record as the page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    /// `AuditEvent.recorded`, an instant.
    pub recorded: String,
    /// `AuditEvent.type`, as the record displays it.
    pub event: Option<String>,
    /// The operation the record names.
    pub operation: Option<String>,
    /// `AuditEvent.action`.
    pub action: Option<Action>,
    /// `AuditEvent.outcome`.
    pub outcome: Option<Outcome>,
    /// `AuditEvent.outcomeDesc`.
    pub outcome_line: Option<String>,
    /// The system that recorded the event.
    pub source: Option<String>,
    /// The id of the request the record is about.
    pub request_id: Option<String>,
    /// Who took part.
    pub participants: Vec<Participant>,
    /// The patient the record names.
    pub subject: Subject,
    /// The patient's EHR, when the patient list holds it.
    pub ehr_id: Option<Uuid>,
    /// The other objects the record names.
    pub objects: Vec<Object>,
    /// The stored document as indented JSON, the patient's identifier and
    /// every query masked.
    pub document: String,
}

impl Shown {
    /// The page of `record`, whose patient is `subject` in the EHR `ehr_id`.
    #[must_use]
    pub fn of(record: Record, subject: Subject, ehr_id: Option<Uuid>) -> Self {
        let Record {
            event, document, ..
        } = record;
        let AuditEvent { entity, agent, .. } = &event;
        Self {
            event: written(&event.kind),
            operation: event.operation().map(str::to_owned),
            source: event
                .source
                .as_ref()
                .and_then(|source| source.observer.as_ref())
                .and_then(Who::name)
                .map(str::to_owned),
            request_id: entity
                .iter()
                .find(|entity| entity.is_request())
                .and_then(Entity::value)
                .map(|value| value.expose().to_owned()),
            participants: agent.iter().map(Participant::from).collect(),
            objects: entity
                .iter()
                .filter(|entity| !entity.is_patient() && !entity.is_request())
                .map(Object::from)
                .collect(),
            action: event.action,
            outcome: event.outcome,
            subject,
            ehr_id,
            document,
            outcome_line: event.outcome_desc,
            recorded: event.recorded,
        }
    }
}
