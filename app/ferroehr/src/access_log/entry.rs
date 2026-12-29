// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one recording path's last step: the draft `ACCESS_LOG_ENTRY` an access
//! record writes (#5126).
//!
//! Every access the platform records reaches the system log as one
//! [`AuditEvent`], from the REST middleware or from the service layer, and the
//! drain turns each event that is an access to EHR data into one entry,
//! written in the transaction that stores the event's own record
//! ([`crate::system_log::store::AuditStore::insert_batch`]). An access that
//! reaches several EHRs already arrives as one event per EHR, joined by the
//! request id, so it writes one entry per EHR (IHE BALP 1:52.4.1.6,
//! `docs/specs/ihe-balp/`). A refusal is an entry like any other, and so is a
//! read of the access log itself (DICOM PS3.15 A.5.3.2 "Audit Log Used").
//!
//! An entry carries no data value of the EHR: items name objects and versions,
//! and a query is named by its stored name or the digest of its text (GDPR Art
//! 5(1)(c), `docs/law/eu/gdpr/text.html`). The draft is FerroEHR's
//! change proposal and no openEHR release, so no openEHR spec governs this
//! module: our own design.

use openehr_base::containers::NonEmptyVec;
use openehr_base::v1_3::base_types::identification::generic_id::GenericId;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::object_ref::{ObjectRef, ObjectRefData};
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_rm::draft::access_control::terminology::log::{
    AccessorKind, Action, Authorisation, Outcome,
};
use openehr_rm::draft::access_control::terminology::{Term, coded_text};
use openehr_rm::v1_2::common::generic::party_identified::{PartyIdentified, PartyIdentifiedData};
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::common::generic::party_self::PartySelf;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};

use crate::access_log::search::LOG_RECORD;
#[cfg(feature = "fhir")]
use crate::access_log::view::LogReader;
use crate::system_log::binding::{BindingCode, BindingRecord, Identified};
use crate::system_log::event::{
    AccessDecision, AccessDomain, ActingMode, AuditEvent, EntryScope, EventActionCode,
    EventOutcome, EventType, OPERATION_SYSTEM, ObjectClass,
};
#[cfg(feature = "fhir")]
use crate::system_log::message::AuditContext;
#[cfg(feature = "fhir")]
use crate::system_log::store::RecordEnd;
use crate::versioning::audit::dv_date_time;
use openehr_rm::draft::access_log::access_log::access_authorisation::AccessAuthorisation;
use openehr_rm::draft::access_log::access_log::access_channel::AccessChannel;
use openehr_rm::draft::access_log::access_log::access_credential::AccessCredential;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::draft::access_log::access_log::access_origin::AccessOrigin;
use openehr_rm::draft::access_log::access_log::access_outcome::AccessOutcome;
use openehr_rm::draft::access_log::access_log::access_query::AccessQuery;
use openehr_rm::draft::access_log::access_log::access_retention::AccessRetention;
use openehr_rm::draft::access_log::access_log::accessed_item::AccessedItem;
use openehr_rm::draft::access_log::access_log::accessor::Accessor;

/// The terminology of a code a caller declared with no system.
const LOCAL: &str = "local";
/// The class of an access-log entry, which an entry that changes the access
/// log names the entry it changed by.
pub(crate) const LOG_ENTRY: &str = "ACCESS_LOG_ENTRY";
/// The type an entry that reads an EHR's whole access log names the log by:
/// our own design, since the draft names no class for the log itself.
const LOG: &str = "ACCESS_LOG";
/// The `ACCESS_QUERY.language` of a read of the access log through ITI-81.
pub const LOG_SEARCH: &str = "FHIR search";

/// Whether `event` writes an access-log entry.
///
/// An access to EHR data does, a refusal no operation record of its request
/// covers, a read of the log, a change to the log or to what it means, and an
/// access that served several parties, which the entry has as its members.
#[must_use]
pub fn writes_entry(event: &AuditEvent) -> bool {
    match event.entry {
        EntryScope::ByDomain => event.domain == AccessDomain::Ehr || event.parties.is_some(),
        EntryScope::Refusal
        | EntryScope::LogRead
        | EntryScope::LogChange
        | EntryScope::LogMeaning => true,
        EntryScope::Written | EntryScope::Member => false,
    }
}

/// The access-log entry `event` writes, recorded by `system_id` and kept
/// under `retention`; `None` when it writes none ([`writes_entry`]).
///
/// `subject` is the subject of care of the event's EHR, when the drain found
/// one; the entry keeps it with the other facts its projections carry in
/// `other_details` ([`crate::access_log::recorded::details`]).
#[must_use]
pub fn entry_of(
    event: &AuditEvent,
    subject: Option<&str>,
    system_id: &str,
    retention: AccessRetention,
) -> Option<AccessLogEntry> {
    if !writes_entry(event) {
        return None;
    }
    let ehr_id = ehr_id(event);
    let items = ehr_id
        .as_ref()
        .and_then(|_| item(event))
        .map(|item| vec![item]);
    let mut entry = AccessLogEntry {
        uid: HierObjectId::from(uuid::Uuid::now_v7()),
        system_id: system_id.to_owned(),
        time_recorded: dv_date_time(&event.timestamp),
        occurred: None,
        action: Term::coded(action(event)),
        operation: operation(event),
        outcome: outcome(event),
        accessor: accessor(event, system_id),
        ehr_id,
        items,
        query: query(event),
        purposes: nonempty(
            event
                .purpose_codings()
                .into_iter()
                .map(|purpose| {
                    let system = purpose.system.as_deref().unwrap_or(LOCAL);
                    coded_text(system, &purpose.code, &purpose.code)
                })
                .collect(),
        ),
        authorisations: nonempty(authorisations(event)),
        channel: channel(event),
        security_labels: event
            .decided
            .as_ref()
            .and_then(|decided| decided.confidentiality)
            .map(|level| vec![level.coded()]),
        retention,
        other_details: None,
    };
    entry.other_details = details(event, subject, &entry);
    Some(entry)
}

/// The access-log entry `event` writes as its record, its EHR belonging to
/// the subject of care `subject` when the drain found one.
///
/// The audit source records it. A classified access is kept for the period
/// its categories and origins call for
/// ([`crate::access_log::retention::retention`]), any other until the end its
/// record has ([`crate::system_log::fhir::record_end`]).
#[cfg(feature = "fhir")]
#[must_use]
pub fn for_store(
    event: &AuditEvent,
    subject: Option<&str>,
    ctx: &AuditContext,
) -> Option<Box<AccessLogEntry>> {
    if !writes_entry(event) {
        return None;
    }
    let retention = match &event.category {
        Some(category) => crate::access_log::retention::retention(
            &ctx.recording.retention,
            &ctx.recording.log,
            event.timestamp,
            &category.classification,
            event.origins.iter().map(String::as_str),
        ),
        None => crate::access_log::retention::stated(
            match crate::system_log::fhir::record_end(event, ctx) {
                RecordEnd::On(date) => Some(date),
                RecordEnd::Never => None,
            },
            &ctx.recording.log,
        ),
    };
    entry_of(event, subject, &ctx.source_id, retention).map(Box::new)
}

/// `values`, or `None` when there are none, as the draft's optional lists are
/// written.
fn nonempty<T>(values: Vec<T>) -> Option<Vec<T>> {
    (!values.is_empty()).then_some(values)
}

/// The EHR the access addressed. A route segment that is no object id names
/// no EHR, so the entry names none.
fn ehr_id(event: &AuditEvent) -> Option<HierObjectId> {
    // NOTE: BASE `HIER_OBJECT_ID`, a route segment outside its form addresses
    // no EHR, which is legitimately absent.
    event
        .ehr_id
        .as_deref()
        .and_then(|id| HierObjectId::new(id).ok())
}

/// The `access action` the event performed.
fn action(event: &AuditEvent) -> Action {
    if event.entry == EntryScope::LogRead {
        return Action::Read;
    }
    match (event.object, event.action) {
        (ObjectClass::Extract, EventActionCode::Create) => Action::Import,
        (ObjectClass::Extract, _) => Action::Export,
        (ObjectClass::Query, EventActionCode::Read | EventActionCode::Execute) => Action::Query,
        (_, EventActionCode::Read | EventActionCode::Execute) if event.query.is_some() => {
            Action::Query
        }
        (_, EventActionCode::Create) => Action::Create,
        (_, EventActionCode::Update) => Action::Update,
        (_, EventActionCode::Delete) => Action::Delete,
        (_, EventActionCode::Read | EventActionCode::Execute) => Action::Read,
    }
}

/// The ITS-REST operation the access ran, in the operation code system the
/// FHIR rendering names it by.
fn operation(event: &AuditEvent) -> Option<DvCodedText> {
    match &event.event_type {
        Some(EventType::RestOperation(op)) => Some(coded_text(OPERATION_SYSTEM, op, op)),
        Some(EventType::Login | EventType::Logout) | None => None,
    }
}

/// The access outcome: granted, refused, or failed for any other failure.
fn outcome(event: &AuditEvent) -> AccessOutcome {
    let result = if event.decision == AccessDecision::Refused {
        Outcome::Refused
    } else if event.outcome == EventOutcome::Success {
        Outcome::Granted
    } else {
        Outcome::Failed
    };
    let delivered = (event.outcome == EventOutcome::Success
        && event.decision == AccessDecision::Admitted)
        .then_some(event.result_count)
        .flatten()
        .map(|count| i32::try_from(count).unwrap_or(i32::MAX));
    let refused = event
        .decided
        .as_ref()
        .and_then(|decided| decided.refused.as_ref());
    AccessOutcome {
        result: Term::coded(result),
        reason: refused.map(|refused| Term::coded(refused.code)),
        description: refused.map(|refused| {
            DvText::DvText(DvTextData {
                value: refused.description(),
                hyperlink: None,
                formatting: None,
                mappings: None,
                language: None,
                encoding: None,
            })
        }),
        delivered,
    }
}

/// Who accessed, for whom, and how they authenticated.
fn accessor(event: &AuditEvent, system_id: &str) -> Accessor {
    let binding = event.binding.as_ref();
    let issuer = event.issuer.as_deref().unwrap_or(system_id);
    Accessor {
        kind: Term::coded(accessor_kind(event)),
        party: party(event, issuer),
        provider: provider(event),
        roles: nonempty(
            event
                .role_codings()
                .into_iter()
                .map(|role| {
                    coded_text(
                        role.system.as_deref().unwrap_or(LOCAL),
                        &role.code,
                        &role.code,
                    )
                })
                .collect(),
        ),
        groups: binding.and_then(|binding| nonempty(groups(binding))),
        binding: binding
            .and_then(|binding| binding.code)
            .map(|code| code.term().coded()),
        credential: credential(event),
        delegation: binding.and_then(|binding| {
            nonempty(
                binding
                    .actor_chain
                    .iter()
                    .map(|actor| AccessCredential {
                        issuer: issuer.to_owned(),
                        subject: actor.clone(),
                        client_id: None,
                        token_id: None,
                        assurance: None,
                        authentication_method: None,
                    })
                    .collect(),
            )
        }),
    }
}

/// The `accessor kind`: from the binding when it says, else from how the
/// caller acted.
fn accessor_kind(event: &AuditEvent) -> AccessorKind {
    if let Some(binding) = &event.binding {
        match binding.code {
            Some(BindingCode::SelfPatient) => return AccessorKind::SubjectOfCare,
            Some(BindingCode::External) => return AccessorKind::ExternalPerson,
            Some(BindingCode::Organisation) => return AccessorKind::Organisation,
            Some(BindingCode::System) => return AccessorKind::System,
            _ if binding.representation.is_some() => return AccessorKind::Representative,
            _ => {}
        }
    }
    match event.actor.mode {
        Some(ActingMode::Delegated) => AccessorKind::DelegatedPerson,
        Some(ActingMode::External) => AccessorKind::ExternalPerson,
        Some(ActingMode::System | ActingMode::Client) => AccessorKind::System,
        Some(ActingMode::Person) | None => AccessorKind::Person,
    }
}

/// The accessing party: the subject of care as `PARTY_SELF`, a bound party by
/// its reference, anyone else by the login the credential names.
fn party(event: &AuditEvent, issuer: &str) -> PartyProxy {
    let binding = event.binding.as_ref();
    if binding.is_some_and(|binding| binding.code == Some(BindingCode::SelfPatient)) {
        return PartyProxy::PartySelf(PartySelf { external_ref: None });
    }
    if let Some(party) = binding.and_then(|binding| binding.party.as_ref()) {
        return PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(
            PartyIdentifiedData {
                external_ref: Some(Box::new(party_ref(
                    &party.namespace,
                    &party.class,
                    &party.id,
                ))),
                name: None,
                identifiers: None,
            },
        ));
    }
    let login = if event.user_id.is_empty() {
        "UNKNOWN"
    } else {
        event.user_id.as_str()
    };
    PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(PartyIdentifiedData {
        external_ref: None,
        name: None,
        identifiers: Some(NonEmptyVec::of(DvIdentifier {
            issuer: Some(issuer.to_owned()),
            assigner: None,
            id: login.to_owned(),
            r#type: Some("login".to_owned()),
        })),
    }))
}

/// A `PARTY_REF` to the party `id` of class `class` in `namespace`.
fn party_ref(namespace: &str, class: &str, id: &str) -> PartyRef {
    PartyRef {
        namespace: namespace.to_owned(),
        r#type: class.to_owned(),
        id: object_id(id),
    }
}

/// `id` as a `HIER_OBJECT_ID` when it reads as one, else a local
/// `GENERIC_ID`.
fn object_id(id: &str) -> ObjectId {
    // NOTE: BASE `GENERIC_ID`, a party id outside the `HIER_OBJECT_ID` form is
    // legitimately a local generic id.
    HierObjectId::new(id).map_or_else(
        |_| {
            ObjectId::GenericId(GenericId {
                value: id.to_owned(),
                scheme: LOCAL.to_owned(),
            })
        },
        ObjectId::HierObjectId,
    )
}

/// The `GROUP` parties the binding matched.
fn groups(binding: &BindingRecord) -> Vec<PartyRef> {
    let namespace = binding
        .party
        .as_ref()
        .map_or(LOCAL, |party| party.namespace.as_str());
    binding
        .groups
        .iter()
        .map(|group| party_ref(namespace, "GROUP", group))
        .collect()
}

/// The provider the caller acted for, as the binding names it (EHDS Annex II
/// 3.2(a)).
fn provider(event: &AuditEvent) -> Option<PartyIdentified> {
    let Identified { issuer, id } = event.binding.as_ref()?.provider.as_ref()?;
    Some(PartyIdentified::PartyIdentified(PartyIdentifiedData {
        external_ref: None,
        name: None,
        identifiers: Some(NonEmptyVec::of(DvIdentifier {
            issuer: Some(issuer.clone()),
            assigner: None,
            id: id.clone(),
            r#type: Some("provider".to_owned()),
        })),
    }))
}

/// The credential the caller presented, named by its issuer, subject, client
/// and token id, never the token; `None` without an issuer and a subject.
fn credential(event: &AuditEvent) -> Option<AccessCredential> {
    let issuer = event
        .issuer
        .as_deref()
        .filter(|issuer| !issuer.is_empty())?;
    (!event.user_id.is_empty()).then(|| AccessCredential {
        issuer: issuer.to_owned(),
        subject: event.user_id.clone(),
        client_id: event.client_id.clone(),
        token_id: event.token_id.clone(),
        assurance: event
            .actor
            .assurance_level
            .map(|level| coded_text(LOCAL, level.as_str(), level.as_str())),
        authentication_method: None,
    })
}

/// The object the access addressed in its EHR, with its categories and
/// origins; `None` when the record names nothing the draft can name.
fn item(event: &AuditEvent) -> Option<AccessedItem> {
    let rm_type = match event.entry {
        EntryScope::LogChange => Some(LOG_ENTRY),
        EntryScope::LogRead => Some(LOG_RECORD),
        _ => rm_type(event.object),
    };
    let addressed = event.object_id.as_deref();
    // NOTE: BASE `OBJECT_VERSION_ID`, an id outside its form names a versioned
    // object, which is legitimately no version.
    let version_id = addressed.and_then(|id| ObjectVersionId::new(id).ok());
    let object = match (&version_id, addressed, rm_type) {
        (None, Some(id), Some(rm_type)) => Some(local_ref(rm_type, id)),
        // NOTE: our own design, a read of an EHR's whole log names the log of that EHR.
        (None, None, _) if event.entry == EntryScope::LogRead => {
            event.ehr_id.as_deref().map(|ehr| local_ref(LOG, ehr))
        }
        _ => None,
    };
    let categories = event.category.as_ref().map_or_default(|category| {
        category
            .classification
            .categories()
            .keys()
            .map(|category| coded_text(category.system(), category.code(), category.code()))
            .collect::<Vec<_>>()
    });
    if object.is_none() && version_id.is_none() && categories.is_empty() {
        return None;
    }
    Some(AccessedItem {
        object,
        version_id,
        rm_type: rm_type.map(str::to_owned),
        archetype_id: None,
        template_id: None,
        paths: None,
        categories: nonempty(categories),
        origins: nonempty(
            event
                .origins
                .iter()
                .map(|origin| AccessOrigin {
                    system_id: origin.clone(),
                    endpoint: None,
                    location: None,
                })
                .collect(),
        ),
        was_delivered: event.outcome == EventOutcome::Success
            && event.decision == AccessDecision::Admitted
            && matches!(
                event.action,
                EventActionCode::Read | EventActionCode::Execute
            ),
    })
}

/// Whether the record of `event` names its objects, so that its categories and
/// origins are theirs, as [`LogReader::names_objects`] says of its entry for the
/// person.
#[cfg(feature = "fhir")]
#[must_use]
pub(crate) fn names_objects(event: &AuditEvent) -> bool {
    let Some(id) = event.object_id.as_deref() else {
        return false;
    };
    let classes = LogReader::DelayedPerson.object_classes();
    ObjectVersionId::new(id).is_ok()
        || rm_type(event.object).is_some_and(|class| classes.contains(&class))
}

/// The item a read of the object `id` of class `class` names, as [`entry_of`]
/// writes it for the access to one EHR a query served: the object, delivered
/// when the query was granted, with no category or origin of its own.
#[must_use]
pub(crate) fn read_item(class: &str, id: &str, delivered: bool) -> AccessedItem {
    AccessedItem {
        object: Some(local_ref(class, id)),
        version_id: None,
        rm_type: Some(class.to_owned()),
        archetype_id: None,
        template_id: None,
        paths: None,
        categories: None,
        origins: None,
        was_delivered: delivered,
    }
}

/// A local `OBJECT_REF` to the object `id` of class `class`.
fn local_ref(class: &str, id: &str) -> ObjectRef {
    ObjectRef::ObjectRef(ObjectRefData {
        namespace: LOCAL.to_owned(),
        r#type: class.to_owned(),
        id: object_id(id),
    })
}

/// The RM class of an object of `class`; `None` for one outside the EHR.
const fn rm_type(class: ObjectClass) -> Option<&'static str> {
    match class {
        ObjectClass::Ehr => Some("EHR"),
        ObjectClass::Composition => Some("COMPOSITION"),
        ObjectClass::Contribution => Some("CONTRIBUTION"),
        ObjectClass::Directory => Some("FOLDER"),
        ObjectClass::Extract => Some("EXTRACT"),
        ObjectClass::Query
        | ObjectClass::Template
        | ObjectClass::QueryDefinition
        | ObjectClass::Demographic
        | ObjectClass::ApplicationActivity
        | ObjectClass::Authentication => None,
    }
}

/// The query the access ran, named and never quoted, with the rows it served.
fn query(event: &AuditEvent) -> Option<AccessQuery> {
    event.query.as_ref().map(|naming| AccessQuery {
        stored_query: naming.stored.clone(),
        language: Some(naming.language.to_owned()),
        text_digest: Some(naming.text_digest.clone()),
        text: None,
        rows: event
            .result_count
            .map(|rows| i32::try_from(rows).unwrap_or(i32::MAX)),
    })
}

/// A ground of the `access authorisation` term `kind`, naming nothing else.
#[must_use]
pub(crate) fn authorisation(kind: Authorisation) -> AccessAuthorisation {
    AccessAuthorisation {
        kind: Term::coded(kind),
        policy: None,
        name: None,
        version: None,
        reference: None,
        legal_grounds: None,
        reason: None,
        care: None,
    }
}

/// The authorisations the access ran under: the decision grounds the access
/// decision gave, then the agreement, the representation and the data permit.
fn authorisations(event: &AuditEvent) -> Vec<AccessAuthorisation> {
    let mut authorisations = event
        .decided
        .as_ref()
        .map_or_default(|decided| decided.grounds.clone());
    let kind = authorisation;
    let binding = event.binding.as_ref();
    if let Some(agreement) = binding.and_then(|binding| binding.agreement.as_ref()) {
        authorisations.push(AccessAuthorisation {
            name: Some(agreement.name.clone()),
            version: Some(agreement.version.clone()),
            legal_grounds: agreement
                .legal_ground
                .as_ref()
                .map(|ground| vec![coded_text(LOCAL, ground, ground)]),
            ..kind(Authorisation::Agreement)
        });
    }
    // NOTE: draft access control package, The Representation as a Stored Fact: the log
    // records which stored representation the access rested on, by its container.
    if let Some(representation) = binding.and_then(|binding| binding.representation.as_ref()) {
        let rested_on = representation.relationship_id.as_ref();
        authorisations.push(AccessAuthorisation {
            reference: Some(identifier(rested_on.unwrap_or(&representation.represented))),
            ..kind(Authorisation::Representation)
        });
    }
    if let Some(permit) = &event.permit {
        authorisations.push(AccessAuthorisation {
            reference: Some(identifier(permit)),
            ..kind(Authorisation::Permit)
        });
    }
    authorisations
}

/// A `DV_IDENTIFIER` holding `id` alone.
fn identifier(id: &str) -> DvIdentifier {
    DvIdentifier {
        issuer: None,
        assigner: None,
        id: id.to_owned(),
        r#type: None,
    }
}

/// The request the access arrived in; `None` when the record names neither
/// its request id nor its client address.
fn channel(event: &AuditEvent) -> Option<AccessChannel> {
    (event.request_id.is_some() || event.client_ip.is_some()).then(|| AccessChannel {
        interface: None,
        request_id: event.request_id.clone(),
        correlation_id: event
            .binding
            .as_ref()
            .and_then(|binding| binding.agreement.as_ref())
            .and_then(|agreement| agreement.correlation_id.clone()),
        client_address: event.client_ip.clone(),
    })
}

/// FerroEHR's access details of the access `event` records, which its
/// projections read ([`crate::access_log::recorded::details`]).
#[cfg(feature = "fhir")]
fn details(
    event: &AuditEvent,
    subject: Option<&str>,
    core: &AccessLogEntry,
) -> Option<openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure> {
    crate::access_log::recorded::details(event, subject, core)
}

/// A slim build projects no entry, so its entries keep no access details.
#[cfg(not(feature = "fhir"))]
fn details(
    _event: &AuditEvent,
    _subject: Option<&str>,
    _core: &AccessLogEntry,
) -> Option<openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure> {
    None
}

#[cfg(test)]
mod tests;
