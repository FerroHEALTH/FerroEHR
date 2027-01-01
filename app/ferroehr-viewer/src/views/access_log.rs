// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access log page props: who accessed the record, and how.
//!
//! Each record is drawn from the draft access log package's
//! `ACCESS_LOG_RECORD` (`docs/specifications/access-log`, the package page):
//! when it was recorded, what the accessor did and reached, and how it ended.
//!
//! A coded value travels as its code and its rubric, so the page names a term
//! of the package's groups in the user's language and falls back to the
//! rubric for a term it does not know. No justification reason, query text,
//! credential subject or client address reaches the page: the page draws
//! none of them.
//!
//! FerroEHR records a bound accessor by reference alone, so the log holds no
//! name of theirs. The handler reads the names of the parties its user may
//! read, and an accessor without one says why there is none.

use std::collections::BTreeMap;
use std::fmt;

use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_rm::draft::access_log::access_log::access_authorisation::AccessAuthorisation;
use openehr_rm::draft::access_log::access_log::access_care_ground::AccessCareGround;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use openehr_rm::draft::access_log::access_log::accessed_item::AccessedItem;
use openehr_rm::draft::access_log::access_log::accessor::Accessor;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The `ACCESSED_ITEM.rm_type` of a read of the access log itself (the
/// draft's recording rule 4).
const LOG_RECORD: &str = "ACCESS_LOG_RECORD";

/// The `accessor kind` code of the subject of care
/// (`HL7_SecurityRoleType|datasubject`).
const SUBJECT_OF_CARE: &str = "datasubject";

/// The `DV_IDENTIFIER.type` FerroEHR gives the login of an unbound caller.
const LOGIN: &str = "login";

/// A coded value: its code and its rubric.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Coded {
    /// The `defining_code.code_string`.
    pub code: String,
    /// The `value`, the term's rubric.
    pub rubric: String,
}

impl From<&DvCodedText> for Coded {
    fn from(coded: &DvCodedText) -> Self {
        Self {
            code: coded.defining_code.code_string.clone(),
            rubric: coded.value.clone(),
        }
    }
}

/// Why an accessor the log holds by reference has no name on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Unnamed {
    /// The CDR answers no such party to the user.
    Hidden,
    /// The read of the names failed.
    Failed,
}

/// Who accessed, as the page names them.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Who {
    /// The `accessor kind`.
    pub kind: Coded,
    /// The party's name: the one the record gives, else the one of the party
    /// it refers to.
    pub name: Option<String>,
    /// Why a party the record refers to has no name here.
    pub unnamed: Option<Unnamed>,
    /// The party the record refers to and does not name, by its
    /// versioned-object id. The page has no use for it.
    #[serde(skip)]
    party: Option<String>,
    /// The login the credential named, for a caller bound to no party.
    pub login: Option<String>,
    /// Whether the party is the subject of care (`PARTY_SELF`).
    pub is_subject: bool,
    /// The roles the accessor held, by rubric.
    pub roles: Vec<String>,
    /// The organisation the accessor acted for: its name, or its identifier
    /// with the issuer.
    pub provider: Option<String>,
}

impl fmt::Debug for Who {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Who")
            .field("kind", &self.kind.code)
            .finish_non_exhaustive()
    }
}

impl From<&Accessor> for Who {
    fn from(accessor: &Accessor) -> Self {
        let (name, identifiers, reference, is_subject) = match &accessor.party {
            PartyProxy::PartySelf(_) => (None, None, None, true),
            PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) => (
                party.name.clone(),
                party.identifiers.as_deref(),
                party.external_ref.as_deref(),
                false,
            ),
            PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(party)) => (
                party.name.clone(),
                party.identifiers.as_deref(),
                party.external_ref.as_deref(),
                false,
            ),
        };
        let reference = reference.filter(|_| name.is_none());
        // NOTE: our own design, a party of this CDR has a UUID; a reference to any other leads to no name.
        let party = reference
            .and_then(|reference| match &reference.id {
                ObjectId::HierObjectId(id) => id.value().parse::<Uuid>().ok(),
                _ => None,
            })
            .map(|id| id.to_string());
        let login = identifiers
            .unwrap_or_default()
            .iter()
            .find(|identifier| identifier.r#type.as_deref() == Some(LOGIN))
            .map(|identifier| identifier.id.clone());
        let provider = accessor.provider.as_ref().and_then(|provider| {
            let (name, identifiers) = match provider {
                PartyIdentified::PartyIdentified(party) => (&party.name, &party.identifiers),
                PartyIdentified::PartyRelated(party) => (&party.name, &party.identifiers),
            };
            name.clone().or_else(|| {
                identifiers.as_deref()?.first().map(|identifier| {
                    identifier.issuer.as_ref().map_or_else(
                        || identifier.id.clone(),
                        |issuer| format!("{issuer} / {}", identifier.id),
                    )
                })
            })
        });
        Self {
            kind: Coded::from(&accessor.kind),
            name,
            unnamed: reference.map(|_| Unnamed::Hidden),
            party,
            login,
            is_subject,
            roles: accessor
                .roles
                .iter()
                .flatten()
                .map(|role| role.value.clone())
                .collect(),
            provider,
        }
    }
}

/// One item the access reached.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reached {
    /// The reference model type, such as `COMPOSITION`.
    pub rm_type: Option<String>,
    /// The template the item was committed under.
    pub template: Option<String>,
    /// The version accessed, when one was.
    pub version: Option<String>,
    /// Whether the item was delivered or written, rather than withheld.
    pub delivered: bool,
}

impl fmt::Debug for Reached {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reached")
            .field("rm_type", &self.rm_type)
            .finish_non_exhaustive()
    }
}

impl From<&AccessedItem> for Reached {
    fn from(item: &AccessedItem) -> Self {
        Self {
            rm_type: item.rm_type.clone(),
            template: item.template_id.as_ref().map(|id| id.value.clone()),
            version: item.version_id.as_ref().map(|id| id.value().to_owned()),
            delivered: item.was_delivered,
        }
    }
}

/// The exceptional ground an access stood on, which the page marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ground {
    /// An access justification the accessor stated.
    Justification,
    /// Emergency access.
    Emergency,
}

impl Ground {
    /// The exceptional ground among `authorisations`, emergency first.
    fn of(authorisations: &[AccessAuthorisation]) -> Option<Self> {
        let has = |code: &str| {
            authorisations
                .iter()
                .any(|authorisation| authorisation.kind.defining_code.code_string == code)
        };
        if has("emergency") {
            Some(Self::Emergency)
        } else if has("justification") {
            Some(Self::Justification)
        } else {
            None
        }
    }
}

impl Who {
    /// The party whose name the page has still to read.
    #[must_use]
    pub fn party(&self) -> Option<&str> {
        self.party.as_deref()
    }

    /// Names the accessor from `known`, the names by party id, `None` when
    /// their read failed.
    pub fn name_from(&mut self, known: Option<&BTreeMap<String, String>>) {
        let Some(party) = self.party.as_deref() else {
            return;
        };
        self.name = known.and_then(|known| known.get(party).cloned());
        self.unnamed = match (known, &self.name) {
            (None, _) => Some(Unnamed::Failed),
            (Some(_), None) => Some(Unnamed::Hidden),
            (Some(_), Some(_)) => None,
        };
    }
}

/// One entry of the log, as the list draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The entry's uid.
    pub uid: String,
    /// When it was recorded, an ISO 8601 date-time.
    pub recorded: String,
    /// Who accessed.
    pub accessor: Who,
    /// The `access action`.
    pub action: Coded,
    /// What the access reached.
    pub reached: Vec<Reached>,
    /// The `access outcome`.
    pub outcome: Coded,
    /// The exceptional ground the access stood on.
    pub ground: Option<Ground>,
    /// Whether the entry is the subject of care reading their own log.
    pub own_log_read: bool,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("uid", &self.uid)
            .finish_non_exhaustive()
    }
}

impl From<&AccessLogEntry> for Row {
    fn from(entry: &AccessLogEntry) -> Self {
        let reached: Vec<Reached> = entry.items.iter().flatten().map(Reached::from).collect();
        let accessor = Who::from(&entry.accessor);
        let own_log_read = accessor.kind.code == SUBJECT_OF_CARE
            && reached
                .iter()
                .any(|item| item.rm_type.as_deref() == Some(LOG_RECORD));
        Self {
            uid: entry.uid.value().to_owned(),
            recorded: entry.time_recorded.value.clone(),
            accessor,
            action: Coded::from(&entry.action),
            reached,
            outcome: Coded::from(&entry.outcome.result),
            ground: Ground::of(entry.authorisations.as_deref().unwrap_or_default()),
            own_log_read,
        }
    }
}

/// One record of the list: an entry, or the tombstone that replaced one
/// whose retention ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Listed {
    /// An entry.
    Entry(Box<Row>),
    /// A tombstone.
    #[serde(rename_all = "camelCase")]
    Tombstone {
        /// The removed entry's uid.
        uid: String,
        /// When the removed entry was recorded.
        recorded: String,
        /// When it was removed.
        removed: String,
    },
}

impl Listed {
    /// Who accessed; a tombstone names nobody.
    pub fn accessor_mut(&mut self) -> Option<&mut Who> {
        match self {
            Self::Entry(row) => Some(&mut row.accessor),
            Self::Tombstone { .. } => None,
        }
    }
}

impl From<&AccessLogRecord> for Listed {
    fn from(record: &AccessLogRecord) -> Self {
        match record {
            AccessLogRecord::AccessLogEntry(entry) => Self::Entry(Box::new(Row::from(entry))),
            AccessLogRecord::AccessLogTombstone(tombstone) => Self::Tombstone {
                uid: tombstone.uid.value().to_owned(),
                recorded: tombstone.time_recorded.value.clone(),
                removed: tombstone.time_removed.value.clone(),
            },
        }
    }
}

/// A part of the records of a period, as many as the CDR answers at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    /// The days the period reaches back, `None` for another period.
    pub days: Option<u16>,
    /// The first day of a period from one day to another.
    pub from: Option<jiff::civil::Date>,
    /// Its last day.
    pub to: Option<jiff::civil::Date>,
    /// How many newer records of the period come before this part.
    pub offset: u64,
    /// The instant the period was first read at; every part ends there, so a
    /// record written since moves none.
    pub at: String,
    /// The records of the part, newest first.
    pub rows: Vec<Listed>,
    /// Whether the period can hold older records than this part.
    pub capped: bool,
}

/// One entry, as its page draws it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// What the list draws of it.
    #[serde(flatten)]
    pub row: Row,
    /// The ITS-REST operation, by rubric.
    pub operation: Option<String>,
    /// The `access refusal reason` of an entry that was not granted.
    pub refusal: Option<Coded>,
    /// The purposes of use, by rubric.
    pub purposes: Vec<String>,
    /// The kind of each authorisation the decision relied on.
    pub authorisations: Vec<Coded>,
    /// The care role of the relationship a care ground names.
    pub care_role: Option<Coded>,
    /// The client the credential named.
    pub client: Option<String>,
    /// The request id the channel carried.
    pub request_id: Option<String>,
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("uid", &self.row.uid)
            .finish_non_exhaustive()
    }
}

impl From<&AccessLogEntry> for Entry {
    fn from(entry: &AccessLogEntry) -> Self {
        let authorisations = entry.authorisations.as_deref().unwrap_or_default();
        Self {
            row: Row::from(entry),
            operation: entry
                .operation
                .as_ref()
                .map(|operation| operation.value.clone()),
            refusal: entry.outcome.reason.as_ref().map(Coded::from),
            purposes: entry
                .purposes
                .iter()
                .flatten()
                .map(|purpose| purpose.value.clone())
                .collect(),
            authorisations: authorisations
                .iter()
                .map(|authorisation| Coded::from(&authorisation.kind))
                .collect(),
            care_role: authorisations.iter().find_map(|authorisation| {
                authorisation.care.as_deref().map(|care| match care {
                    AccessCareGround::AccessAttestedCareGround(ground) => Coded::from(&ground.role),
                    AccessCareGround::AccessStoredCareGround(ground) => Coded::from(&ground.role),
                })
            }),
            client: entry
                .accessor
                .credential
                .as_ref()
                .and_then(|credential| credential.client_id.clone()),
            request_id: entry
                .channel
                .as_ref()
                .and_then(|channel| channel.request_id.clone()),
        }
    }
}

/// One record, as its page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Record {
    /// An entry.
    Entry(Box<Entry>),
    /// A tombstone, with the grounds of the entry's removal by rubric.
    #[serde(rename_all = "camelCase")]
    Tombstone {
        /// The removed entry's uid.
        uid: String,
        /// When the removed entry was recorded.
        recorded: String,
        /// When it was removed.
        removed: String,
        /// The grounds of the removal, by rubric.
        grounds: Vec<String>,
    },
}

impl Record {
    /// Who accessed; a tombstone names nobody.
    pub fn accessor_mut(&mut self) -> Option<&mut Who> {
        match self {
            Self::Entry(entry) => Some(&mut entry.row.accessor),
            Self::Tombstone { .. } => None,
        }
    }
}

impl From<AccessLogRecord> for Record {
    fn from(record: AccessLogRecord) -> Self {
        match record {
            AccessLogRecord::AccessLogEntry(entry) => Self::Entry(Box::new(Entry::from(&entry))),
            AccessLogRecord::AccessLogTombstone(tombstone) => Self::Tombstone {
                uid: tombstone.uid.value().to_owned(),
                recorded: tombstone.time_recorded.value.clone(),
                removed: tombstone.time_removed.value.clone(),
                grounds: tombstone
                    .grounds
                    .iter()
                    .map(|ground| ground.value.clone())
                    .collect(),
            },
        }
    }
}
