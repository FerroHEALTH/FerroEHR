// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One composition's props: a version with its commit audit and its content
//! as canonical JSON, the page draws by template path, and the revision
//! history of its versioned object.

use std::collections::BTreeSet;
use std::fmt;

use openehr_rm::v1_2::common::generic::audit_details::AuditDetails;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use serde::Serialize;

use crate::cdr::composition::{Held, VersionUid};
use crate::cdr::left_out::LeftOut;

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

/// Where a version this CDR received was committed first.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Original {
    /// How its author committed it.
    pub commit: Commit,
    /// The id of the system it was committed in.
    pub system: String,
}

impl fmt::Debug for Original {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Original").finish_non_exhaustive()
    }
}

impl From<&AuditDetails> for Original {
    fn from(audit: &AuditDetails) -> Self {
        let system = match audit {
            AuditDetails::AuditDetails(data) => &data.system_id,
            AuditDetails::Attestation(attestation) => &attestation.system_id,
        };
        Self {
            commit: Commit::from(audit),
            system: system.clone(),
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
    /// The version's place in the tree, such as `2`, or `1.1.2` on a branch.
    pub tree: Option<String>,
    /// The composition's name, `None` for a deleted version.
    pub name: Option<String>,
    /// The composition as canonical JSON, `None` for a deleted version.
    pub document: Option<String>,
    /// How the version was committed in this CDR.
    pub commit: Commit,
    /// How it was committed first, `None` for a version written here.
    pub original: Option<Original>,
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
    /// The version `held`, read as `uid`.
    #[must_use]
    pub fn of(uid: &VersionUid, held: &Held) -> Self {
        let version = &held.original;
        let first = version.commit_audit.as_ref();
        Self {
            uid: uid.to_string(),
            number: uid.number(),
            tree: Some(uid.tree().to_owned()),
            name: version
                .data
                .as_ref()
                .map(|composition| text(&composition.name).to_owned()),
            document: version
                .data
                .as_ref()
                .map(openehr_its::json::to_canonical_json),
            commit: Commit::from(held.imported.as_deref().unwrap_or(first)),
            original: held.imported.as_ref().map(|_copy| Original::from(first)),
            lifecycle: version.lifecycle_state.value.clone(),
            signed: version.signature.is_some(),
            attestations: version.attestations.as_ref().map_or(0, |list| list.len()),
        }
    }
}

/// The last version of a branch, as a page links it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Branch {
    /// The version id.
    pub uid: String,
    /// Its place in the tree, such as `1.1.2`.
    pub tree: String,
}

impl Branch {
    /// The branch whose last version is `tip`.
    #[must_use]
    pub fn of(tip: &VersionUid) -> Self {
        Self {
            uid: tip.to_string(),
            tree: tip.tree().to_owned(),
        }
    }
}

/// A composition of a record whose newest version lacks a change made here.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Lacks {
    /// The composition's name.
    pub name: Option<String>,
    /// The last version of each branch that is not in the newest one.
    pub branches: Vec<Branch>,
}

impl fmt::Debug for Lacks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lacks")
            .field("branches", &self.branches)
            .finish_non_exhaustive()
    }
}

/// What the lists of a record may lack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lacking {
    /// The compositions, the one changed last first.
    pub rows: Vec<Lacks>,
    /// Whether the record can hold more of them.
    pub more: bool,
}

impl From<LeftOut> for Lacking {
    fn from(read: LeftOut) -> Self {
        Self {
            more: read.more,
            rows: read
                .rows
                .into_iter()
                .map(|row| Lacks {
                    name: row.name,
                    branches: row.branches.iter().map(Branch::of).collect(),
                })
                .collect(),
        }
    }
}

/// One version of the revision history.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    /// The version id.
    pub uid: String,
    /// The version's trunk number.
    pub number: Option<u32>,
    /// The version's place in the tree, such as `2`, or `1.1.2` on a branch.
    pub tree: Option<String>,
    /// The tree id of the version it follows, when the history holds it.
    pub before: Option<String>,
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
    let trees: BTreeSet<String> = history
        .items
        .iter()
        .filter_map(|item| item.version_id.value().parse::<VersionUid>().ok())
        .map(|uid| uid.tree().to_owned())
        .collect();
    // NOTE: RM 1.2.0 common, REVISION_HISTORY.items: in most-recent-last order.
    history
        .items
        .iter()
        .rev()
        .map(|item| {
            let uid = item.version_id.value().to_owned();
            let parsed = uid.parse::<VersionUid>().ok();
            Revision {
                uid,
                number: parsed.as_ref().and_then(VersionUid::number),
                tree: parsed.as_ref().map(|uid| uid.tree().to_owned()),
                before: parsed
                    .as_ref()
                    .and_then(VersionUid::tree_before)
                    .filter(|before| trees.contains(before)),
                commit: item.audits.first().map(Commit::from),
                later: item.audits.len().saturating_sub(1),
            }
        })
        .collect()
}
