// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entities of the `AuditEvent` of a record that is no classified access.

use ihe_atna::balp::{
    DOMAIN_RESOURCE, Described, Detail, Entity, OTHER, REQUEST_ID, SYSTEM_OBJECT, SecurityLabel,
    What,
};
use secrecy::SecretString;

use super::{Facts, Filled, names_patient, operation};
use crate::system_log::event::{AuditEvent, EventActionCode, ObjectClass, REVIEW_DETAIL};

/// The entity of the request of `event`, when its document names it.
fn transaction(event: &AuditEvent) -> Option<Entity> {
    let id = event.request_id.clone().filter(|_| event.names_request())?;
    Some(Entity::Described(Described {
        what: Some(What::Identifier {
            system: None,
            value: id,
        }),
        kind: REQUEST_ID,
        role: None,
        name: None,
        description: None,
        details: Vec::new(),
        security_labels: Vec::new(),
    }))
}

/// The entities of a record that is no classified access: its request, then
/// the query, or the patient and the object the record names.
/// The object carries its `name`, `detail` and labels in the document alone.
pub(super) fn entities(
    event: &AuditEvent,
    subject: Option<&str>,
    missing: &str,
    filled: Filled,
) -> Vec<Entity> {
    let full = matches!(filled, Filled::Document);
    let mut entities = Vec::new();
    if !matches!(filled, Filled::Facts(Facts::BesideRequest)) {
        entities.extend(transaction(event));
    }
    if event.object.is_query() {
        entities.push(Entity::Query(SecretString::from(
            event
                .object_id
                .clone()
                .unwrap_or_else(|| missing.to_owned()),
        )));
        return entities;
    }
    if names_patient(event, subject)
        && let Some(value) = subject
    {
        let namespace = event.subject_namespace.clone();
        let uri = namespace
            .as_deref()
            .is_some_and(|namespace| url::Url::parse(namespace).is_ok());
        entities.push(Entity::Patient {
            system: namespace.clone().filter(|_| uri),
            value: SecretString::from(value.to_owned()),
            namespace: namespace.filter(|_| !uri),
        });
    }
    if let Some(ehr_id) = event.operated_ehr() {
        entities.push(Entity::Described(Described {
            what: Some(What::Identifier {
                system: None,
                value: ehr_id.to_owned(),
            }),
            kind: OTHER,
            role: None,
            name: full.then(|| "ehr".to_owned()),
            description: None,
            details: Vec::new(),
            security_labels: Vec::new(),
        }));
    }
    // NOTE: BALP 1.1.4 Create, Read, Update and Delete require entity:data (type 2) with what
    // and role, so those records name the operation when they name no object.
    let crud = !matches!(
        event.object,
        ObjectClass::Authentication | ObjectClass::Extract
    ) && matches!(
        event.action,
        EventActionCode::Create
            | EventActionCode::Read
            | EventActionCode::Update
            | EventActionCode::Delete
    );
    let id = event
        .object_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| crud.then(|| operation(event)));
    if let Some(id) = id {
        entities.push(Entity::Described(Described {
            what: Some(What::Identifier {
                system: None,
                value: id,
            }),
            kind: SYSTEM_OBJECT,
            role: crud.then_some(DOMAIN_RESOURCE),
            name: full.then(|| operation(event)),
            description: None,
            details: event
                .review
                .filter(|_| full)
                .map(|level| Detail::new(REVIEW_DETAIL, level.code()))
                .into_iter()
                .collect(),
            security_labels: if full {
                security_labels(event)
            } else {
                Vec::new()
            },
        }));
    }
    entities
}

/// The confidentiality of the record the access reached, as the BALP
/// `entity.securityLabel` of the object it names (HL7 `v3-Confidentiality`).
fn security_labels(event: &AuditEvent) -> Vec<SecurityLabel> {
    event
        .decided
        .as_ref()
        .and_then(|decided| decided.confidentiality)
        .map(|level| SecurityLabel {
            system: CONFIDENTIALITY_SYSTEM.to_owned(),
            version: None,
            code: level.code().to_owned(),
        })
        .into_iter()
        .collect()
}

/// The canonical URL of the HL7 code system the record's confidentiality is
/// coded in (draft access control, Terminology).
const CONFIDENTIALITY_SYSTEM: &str = "http://terminology.hl7.org/CodeSystem/v3-Confidentiality";
