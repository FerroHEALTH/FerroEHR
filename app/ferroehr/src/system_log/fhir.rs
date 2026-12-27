// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR R4 `AuditEvent` of one audit record, written by the shared
//! FerroAUDIT crates on the IHE BALP 1.1.4 patterns.
//!
//! An access to clinical content the middleware classified is the EHDS access
//! record of Regulation (EU) 2025/327 Annex II 3.2: FerroEHR builds the
//! `ehds-logging` [`AccessRecord`] from it and `ehds-logging` writes the BALP
//! `AuditEvent` (the `RESTful` pattern of its action, the categories, the
//! retention, the security labels, the origins and the emergency mark of an
//! access that rested on an emergency justification). Every
//! other record (an authentication, a template or party operation, a failed
//! access, an extract) is an `ihe-atna` BALP [`Exchange`] FerroEHR fills
//! directly. Both are written by `ihe-atna`.

use std::net::IpAddr;

use ehds_logging::balp::ObjectIds;
use ehds_logging::emergency::EmergencyPurposes;
use ehds_logging::label::LabelPolicy;
use ehds_logging::record::{
    AccessRecord, Action, DataSubject, EhrAt, Origin, Outcome, PatientIdentifier, PatientLookup,
    Purpose, Request,
};
use ehds_logging::regulatory::Regulatory;
use ehds_logging::retention::RetentionPolicy;
use ihe_atna::balp::search::SearchFact;
use ihe_atna::balp::{
    APPLICATION, CREATE, CUSTODIAN, Coded, DELETE, DESTINATION_ROLE, DOMAIN_RESOURCE, Described,
    Detail, Direction, EXPORT, Entity, EventKind, Exchange, IMPORT, LOGIN, LOGOUT, NetworkAddress,
    OPERATION, OTHER, Observer, Peer, READ, REQUEST_ID, REST, SEARCH, SOURCE_APPLICATION_SERVER,
    SOURCE_ROLE, SYSTEM_OBJECT, SecurityLabel, UPDATE, USER_AUTHENTICATION, What,
};
use ihe_atna::user::{AccessToken, Code, OnBehalfOf, PurposeOfUse, User};
use secrecy::SecretString;

use crate::system_log::AuditError;
use crate::system_log::event::{
    AuditEvent, EventActionCode, EventOutcome, EventType, OPERATION_SYSTEM, ObjectClass,
    REVIEW_DETAIL,
};
use crate::system_log::fhir_accessor::accessor;
use crate::system_log::message::AuditContext;

/// The canonical-URL prefix of the IHE BALP profiles (v1.1.4).
pub const BALP_PROFILE_BASE: &str = "https://profiles.ihe.net/ITI/BALP/StructureDefinition";

/// The namespace of the openEHR object ids (BASE 1.3.0 `OBJECT_ID.value`) an
/// access record names its data entity by, written as
/// `entity[data].what.identifier.system`.
// NOTE: no specification governs this: our own design; an openEHR object id is no FHIR
// resource, so it is an identifier (FHIR R4 references.html §2.3.0.3) in a namespace we name.
pub const OBJECT_ID_SYSTEM: &str = "urn:openehr:object-id";

/// The policies an access record is written under: how long the store keeps
/// it and the security labels of its categories and origins.
#[derive(Debug, Clone, Default)]
pub struct Recording {
    /// The retention every record states (Art. 9(2), Annex II 3.4).
    pub retention: RetentionPolicy,
    /// The labels of each category and origin (Annex II 3.4).
    pub labels: LabelPolicy,
    /// The access log retention of the access policy in force, whose period
    /// a record outside the EHDS access record is kept for.
    pub log: crate::system_log::retention::LogRetention,
    /// The deployment's declared legal basis, controllers and processors
    /// (`[audit.regulatory]`, Xt-EHR D5.2 §7.2.7).
    pub regulatory: Regulatory,
}

/// The first date `event` may be deleted on once stored.
///
/// A classified access states its own end through `ehds-logging`'s retention
/// policy, by its categories and origins (Regulation (EU) 2025/327 Annex II
/// 3.4); every other record keeps the access policy's period, ending the
/// day after the date of access plus the period, as `ehds-logging` counts an
/// end. A period whose end the calendar cannot hold keeps the record without
/// end.
#[must_use]
pub fn record_end(event: &AuditEvent, ctx: &AuditContext) -> crate::system_log::store::RecordEnd {
    use crate::system_log::store::RecordEnd;
    let ends = match &event.category {
        Some(category) => {
            let origins = origins(event);
            ctx.recording
                .retention
                .retain(
                    event.timestamp,
                    &category.classification,
                    origins.iter().filter_map(Origin::key),
                )
                .ends()
        }
        None => horizon_end(event.timestamp, ctx.recording.log.period),
    };
    ends.map_or(RecordEnd::Never, RecordEnd::On)
}

/// The day after the date of `recorded` plus `horizon`, in UTC; `None` for a
/// record kept forever or an end past the calendar.
fn horizon_end(
    recorded: jiff::Timestamp,
    horizon: crate::system_log::config::Retention,
) -> Option<jiff::civil::Date> {
    use crate::system_log::config::Retention;
    let accessed = recorded.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
    let span = match horizon {
        Retention::Forever => return None,
        Retention::Days(days) => jiff::Span::new().days(i64::from(days)),
        Retention::Years(years) => jiff::Span::new().years(i64::from(years)),
    };
    // NOTE: an end past the calendar's last day is legitimately absent, so the record
    // is kept without end rather than refused.
    accessed.checked_add(span).ok()?.tomorrow().ok()
}

/// Renders a resolved [`AuditEvent`] as a FHIR R4 `AuditEvent` document.
///
/// # Errors
///
/// As [`to_resource`], and [`AuditError::Render`] when the document cannot be
/// written as JSON.
pub fn to_fhir(
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
) -> Result<serde_json::Value, AuditError> {
    to_resource(event, ctx, subject).and_then(|resource| value_of(&resource))
}

/// The JSON value of a written `resource`, as [`to_fhir`] renders it.
///
/// # Errors
///
/// [`AuditError::Render`] when the document cannot be written as JSON.
pub(crate) fn value_of(
    resource: &ihe_atna::balp::AuditEventResource,
) -> Result<serde_json::Value, AuditError> {
    crate::telemetry::conversion::record("audit_event_to_value");
    resource
        .to_value()
        .map(ihe_atna::balp::AuditEventValue::into_value)
        .map_err(|e| AuditError::Render(Box::new(e)))
}

/// Renders a resolved [`AuditEvent`] as the typed FHIR R4 `AuditEvent`.
///
/// A classified access is written as the EHDS access record through
/// `ehds-logging`; every other record as a BALP exchange through `ihe-atna`.
/// `subject` is the patient the subject resolver found behind the record's
/// EHR, `(id, namespace)`.
///
/// # Errors
///
/// [`AuditError::Render`] when the endpoint the record names is not a URL.
pub fn to_resource(
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
) -> Result<ihe_atna::balp::AuditEventResource, AuditError> {
    let endpoint = endpoint(ctx);
    let exchange = match access_record(event, ctx, subject)? {
        Some(record) => ehds_logging::balp::exchange_with(&record, &endpoint, object_ids()?),
        None => exchange(event, ctx, subject, endpoint),
    };
    Ok(exchange.audit_event_resource(&observer(ctx)))
}

/// The search facts of the `AuditEvent` [`to_resource`] writes for `event`,
/// read with no `AuditEvent` written.
///
/// # Errors
///
/// As [`to_resource`].
pub(crate) fn search_facts(
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
) -> Result<Vec<SearchFact<'static>>, AuditError> {
    let endpoint = endpoint(ctx);
    // NOTE: no specification governs this: our own design; FerroEHR receives every exchange it
    // records, so its facts read the observer's source id alone and never its host.
    let observer = Observer {
        source_id: nonempty(&ctx.source_id, &ctx.value_if_missing),
        site: None,
        host: NetworkAddress::MachineName(String::new()),
        source_types: Vec::new(),
    };
    Ok(match access_record(event, ctx, subject)? {
        Some(record) => ehds_logging::balp::search::search_facts_with(
            &record,
            endpoint,
            object_ids()?,
            observer,
        ),
        None => identified(event, ctx, subject, endpoint, false).into_search_facts(observer),
    })
}

/// FerroEHR as the system that records an exchange.
fn observer(ctx: &AuditContext) -> Observer {
    Observer {
        source_id: nonempty(&ctx.source_id, &ctx.value_if_missing),
        site: (!ctx.enterprise_site_id.is_empty()).then(|| ctx.enterprise_site_id.clone()),
        host: NetworkAddress::host(&nonempty(&ctx.server_ip, &ctx.value_if_missing)),
        source_types: vec![SOURCE_APPLICATION_SERVER],
    }
}

/// How an access record names the openEHR object ids FerroEHR passes as its
/// resource: identifiers in [`OBJECT_ID_SYSTEM`], never literal references.
static OBJECT_IDS: std::sync::LazyLock<Result<ObjectIds, url::ParseError>> =
    std::sync::LazyLock::new(|| {
        url::Url::parse(OBJECT_ID_SYSTEM).map(|system| ObjectIds::Identifiers {
            system: Some(system),
        })
    });

/// [`OBJECT_IDS`].
///
/// # Errors
///
/// [`AuditError::Render`] when [`OBJECT_ID_SYSTEM`] is not a URI.
fn object_ids() -> Result<&'static ObjectIds, AuditError> {
    OBJECT_IDS
        .as_ref()
        .map_err(|e| AuditError::Render(Box::new(*e)))
}

/// The address the record names FerroEHR's own agent by: its
/// `[audit] server_host`, a machine name or an IP address, else its source id
/// as a machine name (FHIR R4 `network-type`).
fn endpoint(ctx: &AuditContext) -> NetworkAddress {
    let named = [ctx.server_ip.as_str(), ctx.source_id.as_str()]
        .into_iter()
        .find(|named| !named.is_empty())
        .unwrap_or(ctx.value_if_missing.as_str());
    NetworkAddress::host(named)
}

/// The text the record states an outcome in.
const fn outcome_description(outcome: EventOutcome) -> &'static str {
    match outcome {
        EventOutcome::Success => "Operation performed successfully",
        EventOutcome::MinorFailure | EventOutcome::SeriousFailure => "Operation failed",
    }
}

/// The EHDS access record of `event`, when it is a classified access.
pub(crate) fn access_record(
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
) -> Result<Option<AccessRecord>, AuditError> {
    let Some(category) = event.category.as_ref() else {
        return Ok(None);
    };
    let missing = ctx.value_if_missing.as_str();
    let action = match (event.object, event.action) {
        (ObjectClass::Query, _) | (_, EventActionCode::Execute) => Action::Query,
        (_, EventActionCode::Read) => Action::Read,
        (_, EventActionCode::Create) => Action::Create,
        (_, EventActionCode::Update) => Action::Update,
        (_, EventActionCode::Delete) => Action::Delete,
    };
    let holder = nonempty(&ctx.source_id, missing);
    let purposes: Vec<Purpose> = event
        .purpose_codings()
        .into_iter()
        .map(|coding| Purpose {
            text: event.purpose_text(&coding.code),
            system: coding.system,
            code: coding.code,
        })
        .collect();
    let origins = origins(event);
    let ehrs = event
        .ehr_id
        .iter()
        .map(|ehr_id| EhrAt {
            endpoint: holder.clone(),
            ehr_id: ehr_id.clone(),
            patient: patient_lookup(event, subject),
        })
        .collect();
    let classification = category.classification.clone();
    let retention = ctx.recording.retention.retain(
        event.timestamp,
        &classification,
        origins.iter().filter_map(Origin::key),
    );
    let labels = ctx
        .recording
        .labels
        .label(&classification, origins.iter().filter_map(Origin::key));
    let (accessor, correlation) = accessor(event, missing, purposes.clone())?;
    Ok(Some(AccessRecord {
        action,
        recorded: event.timestamp,
        outcome: outcome(event.outcome),
        outcome_description: Some(outcome_description(event.outcome).to_owned()),
        accessor,
        subject: DataSubject {
            patient: None,
            ehrs,
            population: None,
        },
        categories: classification,
        delivered: event
            .result_count
            .and_then(|count| usize::try_from(count).ok()),
        origin_count: event
            .origin_count
            .and_then(|count| usize::try_from(count).ok())
            .filter(|count| *count > origins.len()),
        origins,
        request: Request {
            id: event.request_id.clone(),
            operation: operation(event),
            operation_system: matches!(event.event_type, Some(EventType::RestOperation(_)))
                .then(|| OPERATION_SYSTEM.to_owned()),
            resource: event.object_id.clone(),
            query: (action == Action::Query)
                .then(|| event.object_id.clone().map(SecretString::from))
                .flatten(),
            stored_query: None,
            client_address: client_address(event),
            correlation,
        },
        retention,
        labels,
        emergency: emergency_mark(event, &purposes),
        inserted: None,
        transformations: Vec::new(),
        // NOTE: Xt-EHR D5.2 §7.2.7; the legal basis the event recorded at the access takes the declared one's place.
        regulatory: ctx.recording.regulatory.overridden_by(&Regulatory {
            legal_basis: event.legal_basis,
            ..Regulatory::default()
        }),
    }))
}

/// The emergency mark of an access that rested on an emergency
/// justification, naming the declared purpose that invoked it (EHDS Art.
/// 11(5)); `None` for any other access.
fn emergency_mark(
    event: &AuditEvent,
    purposes: &[Purpose],
) -> Option<ehds_logging::emergency::Emergency> {
    event.justification.as_ref().filter(|j| j.emergency)?;
    let declared = event.purpose.as_deref()?;
    let invoking: Vec<Purpose> = purposes
        .iter()
        .filter(|purpose| purpose.code == declared)
        .cloned()
        .collect();
    // NOTE: a declared purpose is a non-empty agreed code, which `declare` refuses only when empty.
    EmergencyPurposes::declare(&invoking).ok()?.mark(&invoking)
}

/// The origins of the data an access read, from the systems its `FEEDER_AUDIT`s
/// name.
fn origins(event: &AuditEvent) -> Vec<Origin> {
    // NOTE: Regulation (EU) 2025/327 Annex II 3.2(e): the origin of stored data is the system
    // its FEEDER_AUDIT names, which FerroEHR did not ask, so an origin names no endpoint.
    event
        .origins
        .iter()
        .map(|system_id| Origin {
            endpoint: None,
            node: None,
            system_id: Some(system_id.clone()),
            status: None,
            rows: None,
            version: None,
            created_ehr: None,
            categories: None,
        })
        .collect()
}

/// Whether the patient behind the record's EHR is named: the subject resolver
/// found `(id, namespace)`, found none, or could not ask.
fn patient_lookup(event: &AuditEvent, subject: Option<&str>) -> PatientLookup {
    if !event.names_patient(subject) && event.object != ObjectClass::Query {
        return PatientLookup::Unsupported;
    }
    match subject {
        Some(value) => PatientLookup::Found(vec![PatientIdentifier {
            namespace: event.subject_namespace.clone(),
            value: SecretString::from(value.to_owned()),
        }]),
        None if event.subject_lookup_failed => PatientLookup::Unavailable,
        None => PatientLookup::NotFound,
    }
}

/// The `ihe-assuranceLevel` coding of `level` as the access log codes it
/// through `ehds-logging`: the eIDAS level's URI (RFC 6711) as a code in the
/// URI system, so one access codes its level one way in both records.
fn assurance_coding(level: ferrohealth_smart::assurance::AssuranceLevel) -> Code {
    // NOTE: FHIR R4 terminologies-systems defers an unlisted system to the HL7 OID registry,
    // whose NamingSystem `uri` (2.16.840.1.113883.4.873) is urn:ietf:rfc:3986.
    Code {
        system: Some(String::from("urn:ietf:rfc:3986")),
        code: super::fhir_accessor::assurance(level).uri().to_owned(),
    }
}

/// The BALP exchange of a record that is no classified access.
fn exchange(
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
    endpoint: NetworkAddress,
) -> Exchange {
    let missing = ctx.value_if_missing.as_str();
    let mut exchange = identified(event, ctx, subject, endpoint, true);
    if let OnBehalfOf::User(user) = std::mem::replace(&mut exchange.on_behalf, OnBehalfOf::System) {
        exchange.on_behalf = OnBehalfOf::User(
            user.with_token(event.token_id.clone().map(AccessToken::Jwt))
                .with_policies(event.policies())
                .with_purposes(
                    event
                        .purpose_codings()
                        .into_iter()
                        .map(|coding| PurposeOfUse {
                            text: event.purpose_text(&coding.code),
                            system: coding.system,
                            code: coding.code,
                        })
                        .collect(),
                )
                .with_provider_identifier(event.actor.professional_id.clone())
                .with_assurance(event.actor.assurance_level.map(assurance_coding))
                .with_roles(
                    event
                        .role_codings()
                        .into_iter()
                        .map(|role| Code {
                            system: role.system,
                            code: role.code,
                        })
                        .collect(),
                ),
        );
    }
    if let Direction::Received { client, .. } = &mut exchange.direction {
        client.who = event
            .client_id
            .clone()
            .unwrap_or_else(|| nonempty(&event.user_id, missing));
    }
    exchange.outcome_description = Some(outcome_description(event.outcome).to_owned());
    exchange
}

/// The BALP exchange of a record that is no classified access, with only
/// what its search facts read: the user's identity, the client's address,
/// the pattern and the entities, each with its `name`, `detail` and labels
/// when `full`; [`exchange`] adds the rest.
fn identified(
    event: &AuditEvent,
    ctx: &AuditContext,
    subject: Option<&str>,
    endpoint: NetworkAddress,
    full: bool,
) -> Exchange {
    let missing = ctx.value_if_missing.as_str();
    let user = (!event.user_id.is_empty()).then(|| {
        User::local(event.user_id.clone())
            .with_issuer(event.issuer.clone())
            .with_client_id(event.client_id.clone())
            .with_organisation(event.provider_id().map(str::to_owned))
    });
    let client = Peer {
        who: String::new(),
        network: client_address(event).map_or_else(
            || NetworkAddress::MachineName(missing.to_owned()),
            NetworkAddress::Ip,
        ),
    };
    Exchange {
        kind: kind(event, subject),
        recorded: event.timestamp,
        outcome: balp_outcome(event.outcome),
        outcome_description: None,
        direction: Direction::Received { client, endpoint },
        on_behalf: user.map_or(OnBehalfOf::System, OnBehalfOf::User),
        entities: entities(event, subject, missing, full),
        security: Vec::new(),
    }
}

/// What the BALP pattern of `event` fixes; a `subject` it names as its patient
/// selects the `Patient*` variant, which requires the patient entity.
fn kind(event: &AuditEvent, subject: Option<&str>) -> EventKind {
    let patient = subject.is_some() && names_patient(event, subject);
    let success = event.outcome == EventOutcome::Success;
    let profile = |plain: &'static str, with_patient: &'static str| match (success, patient) {
        (false, _) => "",
        (true, true) => with_patient,
        (true, false) => plain,
    };
    let (client, server) = if event.server_is_data_source() {
        (DESTINATION_ROLE, SOURCE_ROLE)
    } else {
        (SOURCE_ROLE, DESTINATION_ROLE)
    };
    let operation = match &event.event_type {
        Some(EventType::RestOperation(op)) => Some(Coded {
            system: std::borrow::Cow::Borrowed(OPERATION_SYSTEM),
            code: op.clone(),
            display: op.clone(),
        }),
        _ => None,
    };
    let fixed = |event_type: Coded, subtypes: Vec<Coded>, action: &'static str| EventKind {
        profile: "",
        event_type,
        subtypes: subtypes.into_iter().chain(operation.clone()).collect(),
        action,
        client: client.clone(),
        server: server.clone(),
    };
    match (event.object, event.action) {
        (ObjectClass::Authentication, _) => fixed(
            USER_AUTHENTICATION,
            match event.event_type {
                Some(EventType::Login) => vec![LOGIN],
                Some(EventType::Logout) => vec![LOGOUT],
                Some(EventType::RestOperation(_)) | None => Vec::new(),
            },
            "E",
        ),
        (ObjectClass::Extract, EventActionCode::Create | EventActionCode::Update) => {
            fixed(IMPORT, Vec::new(), "C")
        }
        (ObjectClass::Extract, _) => fixed(EXPORT, Vec::new(), "R"),
        (ObjectClass::Query, _) => EventKind {
            profile: profile(
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.Query",
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.PatientQuery",
            ),
            ..fixed(REST, vec![SEARCH], "E")
        },
        (_, EventActionCode::Read) => EventKind {
            profile: profile(
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.Read",
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.PatientRead",
            ),
            ..fixed(REST, vec![READ], "R")
        },
        (_, EventActionCode::Create) => EventKind {
            profile: profile(
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.Create",
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.PatientCreate",
            ),
            ..fixed(REST, vec![CREATE], "C")
        },
        (_, EventActionCode::Update) => EventKind {
            profile: profile(
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.Update",
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.PatientUpdate",
            ),
            ..fixed(REST, vec![UPDATE], "U")
        },
        (_, EventActionCode::Delete) => EventKind {
            profile: profile(
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.Delete",
                "https://profiles.ihe.net/ITI/BALP/StructureDefinition/IHE.BasicAudit.PatientDelete",
            ),
            client: APPLICATION,
            server: CUSTODIAN,
            ..fixed(REST, vec![DELETE], "D")
        },
        (_, EventActionCode::Execute) => fixed(REST, vec![OPERATION], "E"),
    }
}

/// The EHR an administrative operation acted on, such as a restriction of
/// processing: its record names the EHR, and the patient behind it, as the
/// record of an access to one does.
// NOTE: no specification governs which entities the record of an extension operation names:
// our own design (#8365), on the BALP 1.1.4 patterns the deletion of an EHR follows.
fn operated_ehr(event: &AuditEvent) -> Option<&str> {
    event
        .ehr_id
        .as_deref()
        .filter(|_| event.object == ObjectClass::ApplicationActivity)
}

/// Whether the document of `event` names `subject` as its patient.
fn names_patient(event: &AuditEvent, subject: Option<&str>) -> bool {
    event.names_patient(subject) || operated_ehr(event).is_some()
}

/// The entity of the request id of a record of a `RESTful` interaction, when the
/// request had one.
// NOTE: BALP 1.1.4 IHE.BasicAudit.Create, Read, Update, Delete and Query, and the Patient
// patterns derived from them, define entity:transaction 0..1; no pattern defines it for a sign-in.
fn transaction(event: &AuditEvent) -> Option<Entity> {
    if matches!(
        event.object,
        ObjectClass::Authentication | ObjectClass::Extract
    ) {
        return None;
    }
    let id = event.request_id.clone().filter(|id| !id.is_empty())?;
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
/// The object carries its `name`, `detail` and labels when `full`.
fn entities(event: &AuditEvent, subject: Option<&str>, missing: &str, full: bool) -> Vec<Entity> {
    let mut entities: Vec<Entity> = transaction(event).into_iter().collect();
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
    if let Some(ehr_id) = operated_ehr(event) {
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

/// The operation a record names: the ITS-REST operation id, else the DICOM
/// event the resource class audits as.
fn operation(event: &AuditEvent) -> String {
    match &event.event_type {
        Some(EventType::RestOperation(op)) => op.to_string(),
        _ => event.object.event_id(event.action).1.to_owned(),
    }
}

fn client_address(event: &AuditEvent) -> Option<IpAddr> {
    event.client_ip.as_deref()?.parse().ok()
}

const fn outcome(outcome: EventOutcome) -> Outcome {
    match outcome {
        EventOutcome::Success => Outcome::Success,
        EventOutcome::MinorFailure => Outcome::MinorFailure,
        EventOutcome::SeriousFailure => Outcome::SeriousFailure,
    }
}

const fn balp_outcome(outcome: EventOutcome) -> ihe_atna::balp::Outcome {
    match outcome {
        EventOutcome::Success => ihe_atna::balp::Outcome::Success,
        EventOutcome::MinorFailure => ihe_atna::balp::Outcome::MinorFailure,
        EventOutcome::SeriousFailure => ihe_atna::balp::Outcome::SeriousFailure,
    }
}

pub(super) fn nonempty(value: &str, fallback: &str) -> String {
    if value.is_empty() {
        fallback.to_owned()
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod tests;
