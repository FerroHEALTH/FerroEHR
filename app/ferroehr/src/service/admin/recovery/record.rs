// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an external audit repository tells of the withdrawals a lost database held.
//!
//! It is read from the FHIR R4 `AuditEvent`s this server delivered to the
//! repository, as the answers of its search (`Bundle`), one after another in
//! one text.
//!
//! No specification governs a replay after a restore: our own design (#8361).

use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use serde::{Deserialize, Serialize};

use crate::ids::{EhrId, VoId};
use crate::system_log::event::OPERATION_SYSTEM;

/// Why a text of `AuditEvent`s is not replayed. Nothing is done on one.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    /// The text is no sequence of FHIR R4 `Bundle`s and `AuditEvent`s. It can
    /// name a person, so the refusal says where it stops reading alone.
    #[error(
        "the record does not read at line {line} column {column}: it is one FHIR R4 Bundle or \
         AuditEvent after another, and nothing is done"
    )]
    Unreadable {
        /// The line, from 1.
        line: usize,
        /// The column, from 1.
        column: usize,
    },
    /// A document is neither a `Bundle` nor an `AuditEvent`, such as the
    /// `OperationOutcome` of a refused search.
    #[error(
        "document {document} of the record is no Bundle and no AuditEvent, so a search was \
         refused: nothing is done"
    )]
    Refused {
        /// The document, from 1.
        document: usize,
    },
    /// A `Bundle` has a next page.
    // NOTE: FHIR R4 http.html §3.1.0.1.4 (paging): a `next` link says the answer goes on.
    #[error(
        "document {document} of the record has a next page that is not in it, so acts are \
         missing: fetch every page, and nothing is done until then"
    )]
    PageMissing {
        /// The document, from 1.
        document: usize,
    },
    /// No record in the text is of this server.
    #[error(
        "the record holds nothing this server ([audit] source_id {source_id:?}) wrote, so it says \
         nothing of what was withdrawn: nothing is done"
    )]
    NotThisServer {
        /// The audit source id of this server.
        source_id: String,
    },
}

/// What a withdrawal took away, in the order a replay does them: an erasure
/// first, since nothing else is left to do on what it removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An EHR was physically deleted.
    EhrErased,
    /// A party was physically deleted.
    PartyErased,
    /// A party, such as the `ROLE` of a grant, was logically deleted.
    PartyDeleted,
    /// A relationship between parties was logically deleted.
    RelationshipDeleted,
    /// An entry of the access log was erased.
    LogEntryErased,
    /// The objection to research was made or withdrawn.
    ResearchObjection,
    /// A restriction of processing was placed or lifted.
    Restriction,
    /// The access settings of an EHR, which hold an opt-out, were changed.
    AccessSettings,
    /// A party that may hold somebody's access was changed.
    PartyChanged,
}

/// The patient a record names, by the subject reference of the EHR.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Subject {
    pub(super) id: String,
    pub(super) namespace: String,
}

impl std::fmt::Debug for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Subject(..)")
    }
}

/// What a withdrawal was about, as far as its record says.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Target {
    pub(super) ehr: Option<EhrId>,
    pub(super) subject: Option<Subject>,
    pub(super) object: Option<VoId>,
    /// The uid of an access-log entry.
    pub(super) entry: Option<String>,
}

/// One withdrawal the record tells of: the newest of its kind on its target.
#[derive(Debug, Clone)]
pub struct Withdrawal {
    pub(super) kind: Kind,
    pub(super) at: jiff::Timestamp,
    pub(super) target: Target,
    /// The trunk version the act wrote, where the record names it.
    pub(super) version: Option<i32>,
    /// The mark was lifted or withdrawn, for a restriction and an objection.
    pub(super) lifted: bool,
}

/// What the repository tells.
#[derive(Debug, Clone)]
pub struct Withdrawn {
    /// The newest record of this server in the text, of any kind. Of what was
    /// withdrawn later, the text says nothing.
    pub heard_until: jiff::Timestamp,
    /// The records another system wrote, which are left out.
    pub of_others: usize,
    /// The withdrawals, in the order a replay does them.
    pub acts: Vec<Withdrawal>,
}

#[derive(Deserialize)]
#[serde(tag = "resourceType")]
enum Resource {
    Bundle(Bundle),
    AuditEvent(Box<Event>),
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Bundle {
    #[serde(default)]
    link: Vec<Link>,
    #[serde(default)]
    entry: Vec<Entry>,
}

#[derive(Deserialize)]
struct Link {
    relation: String,
}

#[derive(Deserialize)]
struct Entry {
    resource: Option<Resource>,
}

#[derive(Deserialize)]
struct Event {
    recorded: jiff::Timestamp,
    action: Option<String>,
    outcome: Option<String>,
    #[serde(default)]
    subtype: Vec<Coding>,
    source: Source,
    #[serde(default)]
    entity: Vec<Entity>,
}

#[derive(Deserialize)]
struct Coding {
    system: Option<String>,
    code: Option<String>,
}

#[derive(Deserialize)]
struct Source {
    observer: Reference,
}

#[derive(Deserialize)]
struct Reference {
    identifier: Option<Identifier>,
}

#[derive(Deserialize)]
struct Identifier {
    system: Option<String>,
    value: Option<String>,
}

#[derive(Deserialize)]
struct Entity {
    what: Option<Reference>,
    #[serde(rename = "type")]
    kind: Option<Coding>,
    name: Option<String>,
}

impl Entity {
    fn value(&self) -> Option<&str> {
        self.what.as_ref()?.identifier.as_ref()?.value.as_deref()
    }

    // NOTE: FHIR R4 valueset-audit-entity-type: `1` is a person, which BALP 1.1.4
    // entity:patient fixes; `XrequestId` is BALP's own code of entity:transaction.
    fn is_of_type(&self, code: &str) -> bool {
        self.kind
            .as_ref()
            .is_some_and(|kind| kind.code.as_deref() == Some(code))
    }
}

impl Withdrawn {
    /// Reads `text`, the answers of a repository one after another, as the
    /// record of the server whose audit source id is `source_id`.
    ///
    /// # Errors
    /// [`RecordError`]: the text does not read, a page of it is missing, or
    /// it says nothing of this server.
    pub fn read(text: &str, source_id: &str) -> Result<Self, RecordError> {
        let mut events = Vec::new();
        let documents = serde_json::Deserializer::from_str(text).into_iter::<Resource>();
        for (index, document) in documents.enumerate() {
            let number = index.saturating_add(1);
            match document {
                Ok(Resource::AuditEvent(event)) => events.push(*event),
                Ok(Resource::Bundle(bundle)) => {
                    if bundle.link.iter().any(|link| link.relation == "next") {
                        return Err(RecordError::PageMissing { document: number });
                    }
                    for entry in bundle.entry {
                        // NOTE: FHIR R4 bundle.html §2.36.4: a search answer may carry an
                        // OperationOutcome beside its matches, which is no record.
                        if let Some(Resource::AuditEvent(event)) = entry.resource {
                            events.push(*event);
                        }
                    }
                }
                Ok(Resource::Other) => return Err(RecordError::Refused { document: number }),
                Err(stopped) => {
                    return Err(RecordError::Unreadable {
                        line: stopped.line(),
                        column: stopped.column(),
                    });
                }
            }
        }
        let read = events.len();
        events.retain(|event| {
            let observer = event.source.observer.identifier.as_ref();
            observer.and_then(|observer| observer.value.as_deref()) == Some(source_id)
        });
        let Some(heard_until) = events.iter().map(|event| event.recorded).max() else {
            return Err(RecordError::NotThisServer {
                source_id: source_id.to_owned(),
            });
        };
        let of_others = read.saturating_sub(events.len());
        let mut acts: Vec<Withdrawal> = events.iter().filter_map(withdrawal).collect();
        acts.sort_by(|a, b| {
            (a.kind, &a.target)
                .cmp(&(b.kind, &b.target))
                .then(b.at.cmp(&a.at))
        });
        acts.dedup_by(|later, kept| {
            // An act that names nothing is one of its own, so each is told.
            later.kind == kept.kind
                && later.target == kept.target
                && kept.target != Target::default()
        });
        acts.sort_by_key(|act| (act.kind, act.at));
        Ok(Self {
            heard_until,
            of_others,
            acts,
        })
    }
}

/// What the operation `name` withdraws; `None` for any other operation.
fn of_operation(name: &str) -> Option<Kind> {
    Some(match name {
        "admin_ehr_delete" => Kind::EhrErased,
        "admin_party_delete" => Kind::PartyErased,
        "admin_restrict_processing" | "admin_lift_restriction" => Kind::Restriction,
        "admin_access_log_erase" => Kind::LogEntryErased,
        "ehr_access_update" => Kind::AccessSettings,
        "agent_delete"
        | "group_delete"
        | "organisation_delete"
        | "person_delete"
        | "role_delete" => Kind::PartyDeleted,
        "party_relationship_delete" => Kind::RelationshipDeleted,
        "agent_update"
        | "group_update"
        | "organisation_update"
        | "person_update"
        | "role_update"
        | "party_relationship_update"
        | "scim_user_delete"
        | "scim_user_patch"
        | "scim_user_replace"
        | "scim_group_delete"
        | "scim_group_patch"
        | "scim_group_replace" => Kind::PartyChanged,
        _ => return None,
    })
}

/// What the record of an act itself, which names no operation, withdraws by
/// the register among the `named` entities; `None` for any other register.
fn of_register(named: &[&Entity]) -> Option<Kind> {
    [
        ("ehr-delete", Kind::EhrErased),
        ("research-objection", Kind::ResearchObjection),
        ("restriction", Kind::Restriction),
        ("ehr-access", Kind::AccessSettings),
    ]
    .into_iter()
    .find_map(|(register, kind)| in_register(named, register).map(|_| kind))
}

/// What `named` names in `register`: `ehr-wide`, or the id of one object.
fn in_register<'e>(named: &[&'e Entity], register: &str) -> Option<&'e str> {
    named
        .iter()
        .filter_map(|entity| entity.value())
        .find_map(|value| value.strip_prefix(register)?.strip_prefix(':'))
}

/// The patient `event` names under a namespace that is a URI.
fn subject_of(event: &Event) -> Option<Subject> {
    let person = event.entity.iter().find(|entity| entity.is_of_type("1"))?;
    let identifier = person.what.as_ref()?.identifier.as_ref()?;
    Some(Subject {
        id: identifier.value.clone()?,
        namespace: identifier.system.clone()?,
    })
}

/// The withdrawal `event` records; `None` for a record of anything else, and
/// for an act that failed and changed nothing.
fn withdrawal(event: &Event) -> Option<Withdrawal> {
    if event.outcome.as_deref() != Some("0") {
        return None;
    }
    let operation = event
        .subtype
        .iter()
        .find(|subtype| subtype.system.as_deref() == Some(OPERATION_SYSTEM))
        .and_then(|subtype| subtype.code.as_deref());
    let named: Vec<&Entity> = event
        .entity
        .iter()
        .filter(|entity| !entity.is_of_type("1") && !entity.is_of_type("XrequestId"))
        .collect();
    // NOTE: our own design: the record of an act on a mark says by its action whether the mark
    // was made or lifted; the record of a restriction's operation says so by its name.
    let kind = match operation {
        Some(name) => of_operation(name)?,
        None => of_register(&named)?,
    };
    let lifted = operation.map_or(event.action.as_deref() == Some("D"), |name| {
        name == "admin_lift_restriction"
    });
    let mut target = Target {
        ehr: named
            .iter()
            .find(|entity| entity.name.as_deref() == Some("ehr"))
            .and_then(|entity| entity.value()?.parse().ok()),
        subject: subject_of(event),
        ..Target::default()
    };
    let mut version = None;
    match kind {
        Kind::EhrErased if operation.is_some() => {
            target.ehr = target
                .ehr
                .or_else(|| named.iter().find_map(|entity| entity.value()?.parse().ok()));
        }
        Kind::Restriction => {
            let grain = in_register(&named, "restriction");
            target.object = grain.and_then(|of| of.parse().ok());
            // A record that does not say what was restricted is never read as the whole EHR.
            if target.object.is_none() && grain != Some("ehr-wide") {
                target = Target::default();
            }
        }
        Kind::LogEntryErased => {
            target.entry = in_register(&named, "access-log-erasure").map(str::to_owned);
        }
        // The record of a party or of a written version names it by its uid.
        _ if operation.is_some() => {
            let uid = named.iter().find_map(|entity| {
                let value = entity.value()?;
                Some((VoId::from_uid_head(value).ok()?, value))
            });
            target.object = uid.map(|(object, _)| object);
            version = uid.and_then(|(_, uid)| trunk_of(uid));
        }
        _ => {}
    }
    // One act is one target, however many of its records name the patient too, and
    // the patient the record of a party names is that party.
    let of_ehr = matches!(
        kind,
        Kind::EhrErased | Kind::ResearchObjection | Kind::Restriction | Kind::AccessSettings
    );
    if target.ehr.is_some() || !of_ehr || (kind == Kind::AccessSettings && target.object.is_some())
    {
        target.subject = None;
    }
    Some(Withdrawal {
        kind,
        at: event.recorded,
        target,
        version,
        lifted,
    })
}

/// The trunk version `uid` names; `None` for the id of an object alone.
fn trunk_of(uid: &str) -> Option<i32> {
    let uid: ObjectVersionId = uid.parse().ok()?;
    uid.version_tree_id().trunk_version().parse().ok()
}
