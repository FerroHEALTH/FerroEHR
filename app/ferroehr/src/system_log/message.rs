// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The DICOM audit message (DICOM PS3.15 §A.5) of one audit record, built on
//! `ihe-atna`'s message model, which writes the XML (ITI TF-2 §3.20.4.1.2).
//!
//! The record's EHDS categories, the accessing organisation, the purpose of
//! use, the authentication assurance level and the emergency mark have no
//! element in the PS3.15 §A.5 schema, so this rendering omits them; the local
//! store and the FHIR `AuditEvent` carry them. The natural person behind a
//! client application is a second `ActiveParticipant`.

use ihe_atna::atna::message::{
    AccessPoint, ActiveParticipant, AuditMessage, AuditSource, CodedValue, EventIdentification,
    ParticipantObject, SourceType,
};
use secrecy::{SecretSlice, SecretString};

use crate::system_log::AuditError;
use crate::system_log::access_binding::{entities, members};
use crate::system_log::codes::{
    self, Code, NETWORK_ACCESS_POINT_IP, OBJ_ID_ENTITY_OTHER, OBJECT_ROLE_PATIENT,
    OBJECT_ROLE_QUERY, OBJECT_TYPE_OTHER, OBJECT_TYPE_PERSON, OBJECT_TYPE_SYSTEM,
};
use crate::system_log::event::{ActingMode, AuditEvent, EventType, REVIEW_DETAIL};

/// The server-side identity shared by every emitted record.
///
/// The destination node and audit source, and the policies an access record
/// is written under. Built once by the sender from
/// [`super::config::AuditConfig`].
#[derive(Debug, Clone, Default)]
pub struct AuditContext {
    /// `AuditSourceID` and the destination `ActiveParticipant.UserID`.
    pub source_id: String,
    /// The `codeSystemName` of the deployment's role vocabulary on a
    /// `RoleIDCode` (`[audit] role_code_system`).
    pub role_code_system: String,
    /// `AuditEnterpriseSiteID`.
    pub enterprise_site_id: String,
    /// This node's `NetworkAccessPointID` (destination participant).
    pub server_ip: String,
    /// Fill for empty mandatory fields (default `UNKNOWN`).
    pub value_if_missing: String,
    /// The retention and label policies of the EHDS access record.
    #[cfg(feature = "fhir")]
    pub recording: crate::system_log::fhir::Recording,
}

/// Builds the DICOM audit message of a resolved [`AuditEvent`], with the server
/// [`AuditContext`] and the optionally-resolved patient subject id (`None` →
/// `ctx.value_if_missing`).
///
/// # Errors
/// [`AuditError::Render`] when the event's binding record has no form in the
/// access record.
pub fn build(
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
) -> Result<AuditMessage, AuditError> {
    let missing = ctx.value_if_missing.as_str();
    let (event_code, event_text) = event.object.event_id(event.action);
    let client_ip = event
        .client_ip
        .clone()
        .unwrap_or_else(|| missing.to_owned());
    let user_id = nonempty(&event.user_id, missing);
    let (client_role, server_role) = if event.server_is_data_source() {
        (codes::ROLE_DESTINATION, codes::ROLE_SOURCE)
    } else {
        (codes::ROLE_SOURCE, codes::ROLE_DESTINATION)
    };
    let mut participants = requesting_participants(
        event,
        user_id,
        client_ip,
        client_role,
        &ctx.role_code_system,
    );
    participants.push(ActiveParticipant {
        user_id: nonempty(&ctx.source_id, missing),
        alternative_user_id: None,
        user_name: None,
        user_is_requestor: false,
        role_id_codes: vec![coded(server_role)],
        access_point: Some(ip_point(nonempty(&ctx.server_ip, missing))),
    });
    let mut objects: Vec<ParticipantObject> = build_objects(event, subject, missing)
        .into_iter()
        .map(|object| ParticipantObject {
            data_life_cycle: Some(event.action.data_life_cycle()),
            ..object
        })
        .collect();
    objects.extend(binding_objects(event, nonempty(&event.user_id, missing))?);
    Ok(AuditMessage {
        event: EventIdentification {
            event_id: CodedValue::new(event_code, codes::DCM, event_text),
            action: event.action.as_code(),
            date_time: event.timestamp,
            outcome: event.outcome.as_code(),
            type_codes: event
                .event_type
                .as_ref()
                .map(EventType::coded)
                .into_iter()
                .collect(),
            outcome_description: Some(event.outcome.description().to_owned()),
            purposes_of_use: Vec::new(),
        },
        participants,
        source: AuditSource {
            id: nonempty(&ctx.source_id, missing),
            enterprise_site: Some(nonempty(&ctx.enterprise_site_id, missing)),
            type_codes: vec![SourceType {
                code: ihe_atna::atna::codes::SOURCE_APPLICATION_SERVER.to_owned(),
                system_name: None,
                original_text: Some("Application Server process or thread".to_owned()),
            }],
        },
        objects,
    })
}

/// The participant objects of the binding fields (EHDS Annex II 3.2(a), (b)),
/// which PS3.15 §A.5 has no element for: the `ehds-accessor` and
/// `ehds-relayed` objects, each detail as `ehds-logging` writes it in both of
/// its renderings, so this message and the FHIR `AuditEvent` agree.
fn binding_objects(
    event: &AuditEvent,
    user_id: String,
) -> Result<Vec<ParticipantObject>, AuditError> {
    let Some(binding) = &event.binding else {
        return Ok(Vec::new());
    };
    let members =
        members(binding, event.issuer.as_deref()).map_err(|e| AuditError::Render(Box::new(e)))?;
    Ok(entities(members, user_id)
        .into_iter()
        .map(|(name, entries)| ParticipantObject {
            // NOTE: RESTful ATNA Rev. 3.6 Table 3.20.4.2.2.1-1 maps a BALP entity's name to
            // ParticipantObjectName and each detail to a ParticipantObjectDetail.
            name: Some(SecretString::from(name.to_owned())),
            details: entries
                .into_iter()
                .map(|entry| (entry.name.to_owned(), SecretString::from(entry.value)))
                .collect(),
            ..object(
                name.to_owned(),
                OBJECT_TYPE_OTHER,
                None,
                OBJ_ID_ENTITY_OTHER,
            )
        })
        .collect())
}

/// The message of `event` as UTF-8 XML, ready for the syslog frame.
///
/// # Errors
/// [`AuditError::Xml`] when the writer fails, which writing to memory does not.
pub fn to_xml(
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
) -> Result<SecretSlice<u8>, AuditError> {
    build(event, ctx, subject)?
        .to_xml()
        .map_err(|e| AuditError::Xml(Box::new(e)))
}

/// The requesting side's `ActiveParticipant`s (PS3.15 §A.5.1).
///
/// A client application acting for a named professional yields two: the
/// person as requestor with the security roles, and the application at the
/// network address with `client_role`, the data-flow role
/// [`AuditEvent::server_is_data_source`] selects. A professional identifier
/// other than the token subject becomes `UserID`, the subject
/// `AlternativeUserID`.
fn requesting_participants(
    event: &AuditEvent,
    user_id: String,
    client_ip: String,
    client_role: Code,
    role_code_system: &str,
) -> Vec<ActiveParticipant> {
    let held = event
        .roles
        .iter()
        .map(|role| CodedValue::new(role, role_code_system, role));
    // NOTE: DICOM PS3.15 A.5.2 RoleIDCode, "the role(s) the user plays", so the role of the
    // care relationship the access rested on follows the held roles in its own code system.
    let cared = event.care_role_codings().into_iter().map(|coding| {
        CodedValue::new(
            &coding.code,
            coding.system.as_deref().unwrap_or(role_code_system),
            &coding.code,
        )
    });
    let roles: Vec<CodedValue> = held.chain(cared).collect();
    let professional = event
        .actor
        .professional_id
        .as_deref()
        .filter(|id| !id.is_empty());
    if let (Some(ActingMode::Client | ActingMode::Delegated), Some(person)) =
        (event.actor.mode, professional)
    {
        return vec![
            ActiveParticipant {
                user_id: person.to_owned(),
                alternative_user_id: None,
                user_name: None,
                user_is_requestor: event.user_is_requestor,
                role_id_codes: roles,
                access_point: None,
            },
            ActiveParticipant {
                user_id,
                alternative_user_id: None,
                user_name: None,
                user_is_requestor: false,
                role_id_codes: vec![coded(client_role)],
                access_point: Some(ip_point(client_ip)),
            },
        ];
    }
    let (user_id, alternative_user_id) = match professional {
        Some(person) if person != user_id => (person.to_owned(), Some(user_id)),
        _ => (user_id, None),
    };
    let mut role_id_codes = vec![coded(client_role)];
    role_id_codes.extend(roles);
    vec![ActiveParticipant {
        user_id,
        alternative_user_id,
        user_name: None,
        user_is_requestor: event.user_is_requestor,
        role_id_codes,
        access_point: Some(ip_point(client_ip)),
    }]
}

/// Assemble the `ParticipantObjectIdentification` list for an event
/// (DICOM PS3.15 §A.5 / RFC 3881 §5.5 participant-object mapping).
fn build_objects(
    event: &AuditEvent,
    subject: Option<&str>,
    missing: &str,
) -> Vec<ParticipantObject> {
    let mut objects = Vec::new();
    let object_class = event.object;

    if object_class.is_query() {
        // A single Search-Criteria object (ad-hoc → UNKNOWN; stored → query name).
        objects.push(object(
            event
                .object_id
                .clone()
                .unwrap_or_else(|| missing.to_owned()),
            OBJECT_TYPE_SYSTEM,
            Some(OBJECT_ROLE_QUERY),
            codes::OBJ_ID_SEARCH_CRITERIA,
        ));
        return objects;
    }

    if object_class.is_patient_centric() {
        objects.push(object(
            subject.map_or_else(|| missing.to_owned(), str::to_owned),
            OBJECT_TYPE_PERSON,
            Some(OBJECT_ROLE_PATIENT),
            codes::OBJ_ID_PATIENT_NUMBER,
        ));
    }

    if object_class.has_object_uri() {
        // Patient-centric classes already carry the Patient-Number object and
        // add the URI object when the id is known; non-patient classes always
        // carry it, filled with `value_if_missing` when unknown, so no required
        // element is absent (DICOM PS3.15 §A.5).
        let uri = event
            .object_id
            .clone()
            .or_else(|| (!object_class.is_patient_centric()).then(|| missing.to_owned()));
        if let Some(id) = uri {
            // NOTE: DICOM PS3.15 Annex A.5, Tables A.5.1.2.2-1 and A.5.1.2.4-1: a System
            // Object (type 2) whose role "may be omitted", with the URI ID type 12.
            let mut uri = object(id, OBJECT_TYPE_SYSTEM, None, codes::OBJ_ID_URI);
            if let Some(level) = event.review {
                // NOTE: DICOM PS3.15 A.5.3, a ParticipantObjectDetail carries what the object's
                // other elements do not; the detail name is our own (#6141).
                uri.details
                    .push((REVIEW_DETAIL.to_owned(), SecretString::from(level.code())));
            }
            objects.push(uri);
        }
    }

    objects
}

fn object(
    id: String,
    type_code: &'static str,
    type_code_role: Option<&'static str>,
    id_type_code: Code,
) -> ParticipantObject {
    ParticipantObject {
        id: SecretString::from(id),
        type_code: Some(type_code),
        type_code_role,
        data_life_cycle: None,
        id_type_code: coded(id_type_code),
        query: None,
        name: None,
        details: Vec::new(),
    }
}

fn coded(code: Code) -> CodedValue {
    CodedValue::new(code.csd_code, code.code_system, code.original_text)
}

fn ip_point(id: String) -> AccessPoint {
    AccessPoint {
        type_code: NETWORK_ACCESS_POINT_IP,
        id,
    }
}

fn nonempty(value: &str, fallback: &str) -> String {
    if value.is_empty() {
        fallback.to_owned()
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret as _;

    use super::*;
    use crate::system_log::event::{EventActionCode, EventOutcome, EventType, ObjectClass};
    use jiff::Timestamp;
    use openehr_rm::draft::access_control::terminology::Confidentiality;

    fn ctx() -> AuditContext {
        AuditContext {
            source_id: "ferroehr".to_owned(),
            enterprise_site_id: "1f332a66-0000-0000-0000-000000000001".to_owned(),
            server_ip: "10.42.23.77".to_owned(),
            value_if_missing: "UNKNOWN".to_owned(),
            ..AuditContext::default()
        }
    }

    fn event(action: EventActionCode, object: ObjectClass, outcome: EventOutcome) -> AuditEvent {
        let mut e = AuditEvent::new(action, object, outcome);
        e.user_id = "john doe".to_owned();
        e.client_ip = Some("10.216.24.150".to_owned());
        e.timestamp = "2026-07-06T12:00:00Z".parse::<Timestamp>().unwrap();
        e
    }

    fn xml(event: &AuditEvent, subject: Option<&str>) -> String {
        let bytes = to_xml(event, &ctx(), subject).expect("xml");
        String::from_utf8(bytes.expose_secret().to_vec()).expect("utf-8")
    }

    // Redact the volatile EventDateTime before snapshotting.
    macro_rules! assert_audit_snapshot {
        ($name:expr, $xml:expr) => {{
            insta::with_settings!({filters => vec![
                (r#"EventDateTime="[^"]*""#, r#"EventDateTime="[REDACTED]""#),
            ]}, {
                insta::assert_snapshot!($name, $xml);
            });
        }};
    }

    #[test]
    fn golden_ehr_create() {
        // The DICOM PS3.15 §A.5 reference EHR-create success record.
        let mut e = event(
            EventActionCode::Create,
            ObjectClass::Ehr,
            EventOutcome::Success,
        );
        e.ehr_id = Some("7d44b88c-4199-4bad-9765-99c1b0a5f9d3".to_owned());
        let xml = xml(&e, Some("patient-42"));
        assert!(xml.contains(r#"EventActionCode="C""#));
        assert!(xml.contains(r#"EventOutcomeIndicator="0""#));
        assert!(xml.contains(r#"csd-code="110110""#));
        assert!(xml.contains(r#"originalText="Patient Record""#));
        assert!(xml.contains(r#"originalText="Patient Number""#));
        assert!(xml.contains(r#"ParticipantObjectID="patient-42""#));
        assert!(xml.contains(r#"UserID="john doe""#));
        assert!(xml.contains(r#"UserID="ferroehr""#));
        assert_audit_snapshot!("ehr_create_C", xml);
    }

    /// The record of an EHDS Art. 3(3) access delay names the patient and the
    /// held composition, the object its FHIR `AuditEvent` names: a System
    /// Object with no role and the ID type URI (DICOM PS3.15 Tables
    /// A.5.1.2.2-1 and A.5.1.2.4-1).
    #[test]
    fn an_access_delay_record_names_the_patient_and_the_held_composition() {
        let mut e = event(
            EventActionCode::Create,
            ObjectClass::Ehr,
            EventOutcome::Success,
        );
        e.ehr_id = Some("7d44b88c-4199-4bad-9765-99c1b0a5f9d3".to_owned());
        e.object_id = Some("access-delay:0b2c5f1e-8d4a-4c6b-9e7f-3a1d2c4b5e6f".to_owned());
        let objects: Vec<_> = build(&e, &ctx(), Some("patient-42"))
            .expect("a message")
            .objects
            .iter()
            .map(|o| {
                (
                    o.id.expose_secret().to_owned(),
                    o.type_code,
                    o.type_code_role,
                    o.id_type_code.code.clone(),
                    o.id_type_code.system_name.clone(),
                    o.data_life_cycle,
                )
            })
            .collect();
        let owned = |s: &str| s.to_owned();
        assert_eq!(
            objects,
            vec![
                (
                    owned("patient-42"),
                    Some("1"),
                    Some("1"),
                    owned("2"),
                    owned("RFC-3881"),
                    Some("1"),
                ),
                (
                    owned("access-delay:0b2c5f1e-8d4a-4c6b-9e7f-3a1d2c4b5e6f"),
                    Some("2"),
                    None,
                    owned("12"),
                    owned("RFC-3881"),
                    Some("1"),
                ),
            ]
        );
    }

    #[test]
    fn composition_read() {
        let mut e = event(
            EventActionCode::Read,
            ObjectClass::Composition,
            EventOutcome::Success,
        );
        e.object_id = Some("8fa1::ferroehr::1".to_owned());
        let xml = xml(&e, Some("patient-42"));
        assert!(xml.contains(r#"EventActionCode="R""#));
        assert!(xml.contains(r#"originalText="composition""#));
        // Both the patient participant and the object URI participant.
        assert!(xml.contains(r#"originalText="Patient Number""#));
        assert!(xml.contains(r#"originalText="URI""#));
        assert!(xml.contains(r#"ParticipantObjectID="8fa1::ferroehr::1""#));
        assert_audit_snapshot!("composition_read_R", xml);
    }

    #[test]
    fn composition_update() {
        let mut e = event(
            EventActionCode::Update,
            ObjectClass::Composition,
            EventOutcome::Success,
        );
        e.object_id = Some("8fa1::ferroehr::2".to_owned());
        let xml = xml(&e, Some("patient-42"));
        assert!(xml.contains(r#"EventActionCode="U""#));
        assert!(xml.contains(r#"ParticipantObjectID="8fa1::ferroehr::2""#));
        assert_audit_snapshot!("composition_update_U", xml);
    }

    #[test]
    fn composition_delete() {
        let mut e = event(
            EventActionCode::Delete,
            ObjectClass::Composition,
            EventOutcome::Success,
        );
        e.object_id = Some("8fa1::ferroehr::3".to_owned());
        let xml = xml(&e, Some("patient-42"));
        assert!(xml.contains(r#"EventActionCode="D""#));
        assert!(xml.contains(r#"ParticipantObjectID="8fa1::ferroehr::3""#));
        assert_audit_snapshot!("composition_delete_D", xml);
    }

    #[test]
    fn execute_ad_hoc_query() {
        // Ad-hoc query: search criteria = UNKNOWN.
        let e = event(
            EventActionCode::Execute,
            ObjectClass::Query,
            EventOutcome::Success,
        );
        let xml = xml(&e, None);
        assert!(xml.contains(r#"EventActionCode="E""#));
        // Query has the dedicated DICOM EventID 110112 "Query".
        assert!(xml.contains(r#"csd-code="110112""#));
        assert!(xml.contains(r#"originalText="Query""#));
        assert!(xml.contains(r#"originalText="Search Criteria""#));
        assert!(xml.contains(r#"ParticipantObjectID="UNKNOWN""#));
        assert_audit_snapshot!("query_execute_E", xml);
    }

    #[test]
    fn template_upload() {
        let mut e = event(
            EventActionCode::Create,
            ObjectClass::Template,
            EventOutcome::Success,
        );
        e.object_id = Some("vital_signs.v1".to_owned());
        let xml = xml(&e, None);
        assert!(xml.contains(r#"EventActionCode="C""#));
        assert!(xml.contains(r#"csd-code="110100""#));
        assert!(xml.contains(r#"originalText="template""#));
        assert!(xml.contains(r#"ParticipantObjectID="vital_signs.v1""#));
        assert!(xml.contains(r#"originalText="URI""#));
        assert_audit_snapshot!("template_upload_C", xml);
    }

    #[test]
    fn query_definition_store() {
        let mut e = event(
            EventActionCode::Create,
            ObjectClass::QueryDefinition,
            EventOutcome::Success,
        );
        e.object_id = Some("org.example::vitals".to_owned());
        let xml = xml(&e, None);
        assert!(xml.contains(r#"csd-code="110100""#));
        assert!(xml.contains(r#"originalText="query definition""#));
        assert!(xml.contains(r#"ParticipantObjectID="org.example::vitals""#));
        assert!(!xml.contains(r#"originalText="Search Criteria""#));
        assert!(!xml.contains(r#"originalText="Patient Number""#));
    }

    #[test]
    fn template_list_without_id_uses_fill() {
        // A template list has no single object id → URI object with the fill.
        let e = event(
            EventActionCode::Read,
            ObjectClass::Template,
            EventOutcome::Success,
        );
        assert!(xml(&e, None).contains(r#"ParticipantObjectID="UNKNOWN""#));
    }

    #[test]
    fn demographic_read() {
        let mut e = event(
            EventActionCode::Read,
            ObjectClass::Demographic,
            EventOutcome::Success,
        );
        e.object_id = Some("party-77".to_owned());
        let xml = xml(&e, None);
        assert!(xml.contains(r#"csd-code="110110""#));
        assert!(xml.contains(r#"originalText="demographic""#));
        assert!(xml.contains(r#"ParticipantObjectID="party-77""#));
        assert_audit_snapshot!("demographic_read_R", xml);
    }

    /// A write recorded for review carries the detail on the object it
    /// names, as a DICOM `ParticipantObjectDetail` and a BALP
    /// `entity.detail`, and no other write carries it (#6141).
    #[test]
    fn a_write_recorded_for_review_carries_the_detail() {
        let mut e = event(
            EventActionCode::Create,
            ObjectClass::Demographic,
            EventOutcome::Success,
        );
        e.object_id = Some("party-78".to_owned());
        let detail = r#"ParticipantObjectDetail type="review" value="Ug==""#;
        let review = |v: &serde_json::Value| {
            v["entity"].as_array().is_some_and(|entities| {
                entities.iter().any(|entity| {
                    entity["detail"].as_array().is_some_and(|details| {
                        details
                            .iter()
                            .any(|d| d["type"] == "review" && d["valueString"] == "R")
                    })
                })
            })
        };
        let plain = crate::system_log::fhir::to_fhir(&e, &ctx(), None).expect("render");
        assert!(
            !xml(&e, None).contains(detail) && !review(&plain),
            "{plain}"
        );
        e.review = Some(Confidentiality::Restricted);
        let flagged = crate::system_log::fhir::to_fhir(&e, &ctx(), None).expect("render");
        assert!(xml(&e, None).contains(detail), "{}", xml(&e, None));
        assert!(review(&flagged), "{flagged}");
    }

    #[test]
    fn ehr_extract_export_is_patient_and_uri_scoped() {
        // EHR-Extract communication is patient-identifiable clinical data
        // audited for non-repudiation — it carries both a Patient-Number and an
        // object-URI participant (DICOM PS3.15 §A.5 / RFC 3881 §5.5). An
        // outbound (Read) extract uses the dedicated DICOM Export EventID
        // (110106); an inbound (Create) one uses Import (110107).
        let mut e = event(
            EventActionCode::Read,
            ObjectClass::Extract,
            EventOutcome::Success,
        );
        e.object_id = Some("extract::ferroehr::1".to_owned());
        let out = xml(&e, Some("patient-42"));
        assert!(out.contains(r#"csd-code="110106""#));
        assert!(out.contains(r#"originalText="Export""#));
        assert!(out.contains(r#"originalText="Patient Number""#));
        assert!(out.contains(r#"originalText="URI""#));
        assert!(out.contains(r#"ParticipantObjectID="patient-42""#));
        assert!(out.contains(r#"ParticipantObjectID="extract::ferroehr::1""#));

        // The inbound direction resolves to Import (110107).
        let mut imp = event(
            EventActionCode::Create,
            ObjectClass::Extract,
            EventOutcome::Success,
        );
        imp.object_id = Some("extract::ferroehr::2".to_owned());
        let inbound = xml(&imp, Some("patient-42"));
        assert!(inbound.contains(r#"csd-code="110107""#));
        assert!(inbound.contains(r#"originalText="Import""#));
    }

    #[test]
    fn authentication_login_record() {
        // A genuine login: DICOM EventID 110114 "User Authentication" with
        // EventTypeCode 110122 "Login"; no clinical participant object.
        let mut e = event(
            EventActionCode::Execute,
            ObjectClass::Authentication,
            EventOutcome::Success,
        );
        e.event_type = Some(EventType::Login);
        let xml = xml(&e, None);
        assert!(xml.contains(r#"csd-code="110114""#));
        assert!(xml.contains(r#"originalText="User Authentication""#));
        assert!(xml.contains(r#"csd-code="110122""#));
        assert!(xml.contains("<EventTypeCode"));
        assert!(!xml.contains("ParticipantObjectIdentification"));
        assert_audit_snapshot!("authentication_login", xml);
    }

    #[test]
    fn rest_operation_event_type_uses_own_code_system() {
        // The concrete ITS-REST operation is the EventTypeCode under our own
        // `openEHR-ITS-REST` code system name (no external system governs it).
        let mut e = event(
            EventActionCode::Read,
            ObjectClass::Composition,
            EventOutcome::Success,
        );
        e.object_id = Some("8fa1::ferroehr::1".to_owned());
        e.event_type = Some(EventType::rest("composition_get"));
        let xml = xml(&e, Some("patient-42"));
        assert!(xml.contains(r#"csd-code="composition_get""#));
        assert!(xml.contains(r#"codeSystemName="openEHR-ITS-REST""#));
    }

    #[test]
    fn missing_subject_uses_fill() {
        // No resolved subject and no client ip → value_if_missing everywhere.
        let mut e = AuditEvent::new(
            EventActionCode::Create,
            ObjectClass::Ehr,
            EventOutcome::Success,
        );
        e.timestamp = "2026-07-06T12:00:00Z".parse::<Timestamp>().unwrap();
        let xml = xml(&e, None);
        assert!(xml.contains(r#"ParticipantObjectID="UNKNOWN""#));
        assert!(xml.contains(r#"UserID="UNKNOWN""#));
    }

    /// A failed access carries its outcome indicator and the optional
    /// `EventOutcomeDescription` (DICOM PS3.15 §A.5.1), which ITI TF-2 §3.20.7
    /// leaves not specialized.
    #[test]
    fn failed_outcome_indicator() {
        let e = event(
            EventActionCode::Read,
            ObjectClass::Ehr,
            EventOutcome::MinorFailure,
        );
        let xml = xml(&e, None);
        assert!(xml.contains(r#"EventOutcomeIndicator="4""#), "{xml}");
        assert!(
            xml.contains("<EventOutcomeDescription>Operation failed</EventOutcomeDescription>"),
            "{xml}"
        );
    }

    /// The optional DICOM PS3.15 §A.5.1 elements: the audit source type (`4`,
    /// an application server) and each participant object's data life cycle
    /// by action (`1` creation, `3` amendment, `6` access, `14` logical
    /// deletion).
    #[test]
    fn the_optional_dicom_elements_are_written() {
        for (action, stage) in [
            (EventActionCode::Create, "1"),
            (EventActionCode::Update, "3"),
            (EventActionCode::Read, "6"),
            (EventActionCode::Delete, "14"),
        ] {
            let mut e = event(action, ObjectClass::Composition, EventOutcome::Success);
            e.object_id = Some("8fa1::ferroehr::1".to_owned());
            let xml = xml(&e, Some("patient-42"));
            assert!(
                xml.contains(r#"<AuditSourceTypeCode csd-code="4""#),
                "{action:?}: {xml}"
            );
            assert!(
                xml.contains(&format!(r#"ParticipantObjectDataLifeCycle="{stage}""#)),
                "{action:?}: {xml}"
            );
            assert!(
                xml.contains("<EventOutcomeDescription>Operation performed successfully</EventOutcomeDescription>"),
                "{action:?}: {xml}"
            );
        }
    }

    /// A client application acting for a named professional renders the
    /// person as the requesting participant and the application beside it.
    #[test]
    fn a_client_acting_for_a_professional_renders_two_source_participants() {
        let mut e = event(
            EventActionCode::Read,
            ObjectClass::Composition,
            EventOutcome::Success,
        );
        e.user_id = "scheduler-app".to_owned();
        e.actor = crate::system_log::event::ActorAuthentication {
            mode: Some(ActingMode::Client),
            assurance_level: Some(ferrohealth_smart::assurance::AssuranceLevel::High),
            assurance_value: Some("loa-high".to_owned()),
            professional_id: Some("prof-007".to_owned()),
        };
        let xml = xml(&e, None);
        assert!(
            xml.contains(r#"<ActiveParticipant UserID="prof-007" UserIsRequestor="true">"#),
            "{xml}"
        );
        assert!(
            xml.contains(
                r#"<ActiveParticipant UserID="scheduler-app" UserIsRequestor="false" NetworkAccessPointID="10.216.24.150""#
            ),
            "{xml}"
        );
        // PS3.15 §A.5.1 has no element for the assurance level.
        assert!(!xml.contains("loa-high"), "{xml}");
    }

    /// A professional identifier other than the subject is `UserID`, and the
    /// subject is `AlternativeUserID`.
    #[test]
    fn a_professional_identifier_renders_with_the_subject_as_alternative() {
        let mut e = event(
            EventActionCode::Read,
            ObjectClass::Composition,
            EventOutcome::Success,
        );
        e.actor.mode = Some(ActingMode::Person);
        e.actor.professional_id = Some("uzi-12345".to_owned());
        assert!(
            xml(&e, None).contains(r#"UserID="uzi-12345" AlternativeUserID="john doe""#),
            "{e:?}"
        );
    }
}
