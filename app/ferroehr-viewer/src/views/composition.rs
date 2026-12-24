// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One composition's props: a version with its commit audit and its content
//! as canonical JSON, the page draws by template path, and the revision
//! history of its versioned object.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::common::generic::audit_details::AuditDetails;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use crate::cdr::composition::VersionUid;
use crate::cdr::units::UCUM;

/// The text of a `DV_TEXT` or a `DV_CODED_TEXT`.
#[must_use]
pub fn text(value: &DvText) -> &str {
    match value {
        DvText::DvCodedText(coded) => &coded.value,
        DvText::DvText(plain) => &plain.value,
    }
}

/// The name of an identified party, `None` for `PARTY_SELF` or no name.
pub(crate) fn party_name(party: &PartyProxy) -> Option<String> {
    match party {
        PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(identified)) => {
            identified.name.clone()
        }
        PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(related)) => related.name.clone(),
        PartyProxy::PartySelf(_) => None,
    }
}

/// Who a committer is to the record, which says who a nameless one is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CommittedBy {
    /// The record's own person, `PARTY_SELF`, which holds no name.
    Person,
    /// Somebody related to the person, `PARTY_RELATED`, as a representative is.
    Representative,
    /// Anybody else, the CDR itself among them.
    Other,
}

impl From<&PartyProxy> for CommittedBy {
    fn from(party: &PartyProxy) -> Self {
        match party {
            PartyProxy::PartySelf(_) => Self::Person,
            PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(_)) => Self::Representative,
            PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(_)) => Self::Other,
        }
    }
}

/// How a version was committed (RM 1.2.0 common, `AUDIT_DETAILS`).
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    /// When, an RFC 3339 instant.
    pub committed: String,
    /// The committer's name, when the audit names one.
    pub committer: Option<String>,
    /// Who that is to the record.
    pub by: CommittedBy,
    /// The change type's text: creation, amendment, modification, deleted.
    pub change: String,
    /// The audit's own description of the change.
    pub description: Option<String>,
}

impl fmt::Debug for Commit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Commit").finish_non_exhaustive()
    }
}

impl From<&AuditDetails> for Commit {
    fn from(audit: &AuditDetails) -> Self {
        let (at, by, change, description) = match audit {
            AuditDetails::AuditDetails(data) => (
                &data.time_committed.value,
                &data.committer,
                &data.change_type.value,
                data.description.as_deref(),
            ),
            AuditDetails::Attestation(attestation) => (
                &attestation.time_committed.value,
                &attestation.committer,
                &attestation.change_type.value,
                attestation.description.as_deref(),
            ),
        };
        Self {
            committed: at.clone(),
            committer: party_name(by),
            by: CommittedBy::from(&**by),
            change: change.clone(),
            description: description.map(|text| self::text(text).to_owned()),
        }
    }
}

/// One version of a composition, as its pages draw it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    /// The version id.
    pub uid: String,
    /// The version's trunk number.
    pub number: Option<u32>,
    /// The composition's name, `None` for a deleted version.
    pub name: Option<String>,
    /// The composition as canonical JSON, `None` for a deleted version.
    pub document: Option<String>,
    /// How the version was committed.
    pub commit: Commit,
    /// The lifecycle state's text: complete, incomplete, deleted.
    pub lifecycle: String,
    /// Whether the version carries a signature.
    pub signed: bool,
    /// The attestations of the version.
    pub attestations: usize,
}

impl fmt::Debug for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shown")
            .field("number", &self.number)
            .finish_non_exhaustive()
    }
}

impl Shown {
    /// The version `version`, read as `uid`.
    #[must_use]
    pub fn of(uid: &VersionUid, version: &OriginalVersion<Composition>) -> Self {
        Self {
            uid: uid.to_string(),
            number: uid.number(),
            name: version
                .data
                .as_ref()
                .map(|composition| text(&composition.name).to_owned()),
            document: version
                .data
                .as_ref()
                .map(openehr_its::json::to_canonical_json),
            commit: Commit::from(version.commit_audit.as_ref()),
            lifecycle: version.lifecycle_state.value.clone(),
            signed: version.signature.is_some(),
            attestations: version.attestations.as_ref().map_or(0, |list| list.len()),
        }
    }
}

/// A node of a canonical JSON document, as far as its quantities' units need.
#[derive(Deserialize)]
#[serde(untagged)]
enum Node {
    /// An object.
    Object(BTreeMap<String, Node>),
    /// A list.
    List(Vec<Node>),
    /// A text.
    Text(String),
    /// Any other value.
    Other(IgnoredAny),
}

impl Node {
    /// The text this is.
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Object(_) | Self::List(_) | Self::Other(_) => None,
        }
    }

    /// Adds the UCUM code of every quantity below this to `units`.
    fn units(&self, units: &mut BTreeSet<String>) {
        match self {
            Self::Object(members) => {
                let member = |name: &str| members.get(name).and_then(Self::text);
                // NOTE: RM 1.2.0 data_types, DV_QUANTITY.units_system: UCUM when it is not set.
                if member("_type") == Some("DV_QUANTITY")
                    && member("units_system").is_none_or(|system| system == UCUM)
                {
                    units.extend(member("units").map(str::to_owned));
                }
                for node in members.values() {
                    node.units(units);
                }
            }
            Self::List(nodes) => {
                for node in nodes {
                    node.units(units);
                }
            }
            Self::Text(_) | Self::Other(IgnoredAny) => {}
        }
    }
}

/// The UCUM code of every quantity in the canonical JSON `document`.
///
/// # Errors
/// Returns the error of a document that is no JSON.
pub fn quantity_units(document: &str) -> Result<BTreeSet<String>, serde_json::Error> {
    let mut units = BTreeSet::new();
    serde_json::from_str::<Node>(document)?.units(&mut units);
    Ok(units)
}

/// One version of the revision history.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    /// The version id.
    pub uid: String,
    /// The version's trunk number.
    pub number: Option<u32>,
    /// How it was committed: the first audit of the revision.
    pub commit: Option<Commit>,
    /// The audits after the first, the attestations among them.
    pub later: usize,
}

impl fmt::Debug for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Revision")
            .field("number", &self.number)
            .finish_non_exhaustive()
    }
}

/// The revisions of `history`, newest first.
#[must_use]
pub fn revisions(history: &RevisionHistory) -> Vec<Revision> {
    let mut revisions: Vec<Revision> = history
        .items
        .iter()
        .map(|item| {
            let uid = item.version_id.value().to_owned();
            let number = uid
                .parse::<VersionUid>()
                .ok()
                .and_then(|parsed| parsed.number());
            Revision {
                uid,
                number,
                commit: item.audits.first().map(Commit::from),
                later: item.audits.len().saturating_sub(1),
            }
        })
        .collect();
    revisions.sort_by_key(|revision| std::cmp::Reverse(revision.number));
    revisions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ucum_units_of_every_quantity_are_read_once() {
        let document = r#"{"content":[
            {"_type":"DV_QUANTITY","magnitude":37.2,"units":"Cel"},
            {"_type":"DV_QUANTITY","magnitude":37.4,"units":"Cel","normal_range":
                {"upper":{"_type":"DV_QUANTITY","magnitude":38,"units":"[degF]"}}},
            {"_type":"DV_QUANTITY","magnitude":1,"units":"x","units_system":"http://example.org"},
            {"_type":"DV_TEXT","value":"kg","units":"kg"},
            null, true
        ]}"#;
        assert_eq!(
            BTreeSet::from([String::from("Cel"), String::from("[degF]")]),
            quantity_units(document).expect("the document reads")
        );
    }
}
