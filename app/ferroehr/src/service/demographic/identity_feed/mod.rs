// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The PMIR Patient Identity Consumer: FerroEHR applies the Patient Identity
//! Registry's merges, unmerges and links to the patient `PERSON`s (#5693).
//!
//! FerroEHR subscribes with ITI-94 ([`subscribe`], PMIR 1.6.0 §2:3.94) and
//! receives each ITI-93 Mobile Patient Identity Feed message on its feed route
//! ([`receive`], §2:3.93). A message is stored in `party.pmir_message` before
//! it is acknowledged, and in the same transaction every identifier and record
//! subject it splits off a `PERSON` stops resolving on every replica
//! (`pmir_suppression`, the stamp and notification of the caller facts). One
//! replica then applies the messages in arrival order under a lease
//! ([`apply`]), each as one demographic CONTRIBUTION committed in the
//! transaction that marks it applied, so a crash between receipt and commit
//! loses nothing and a redelivery changes nothing.
//!
//! What a message does, read from its content alone:
//!
//! - a **merge** (the deprecated `Patient` with `active` false and a
//!   `replaced-by` link, §2:3.93.4.1.2.4) moves the record subjects of the
//!   merged identity's `PERSON` onto the survivor's and records them;
//! - an **unmerge** (a merged identity announced `active` with no
//!   `replaced-by` link) moves the recorded record subjects back from the
//!   `PERSON` later merges took them to; a message
//!   about a merged identity that states neither is refused, never guessed;
//! - an **update** or **create** makes the `PERSON`'s patient identifiers the
//!   ones the Registry announces: an identifier the announcement no longer
//!   lists is removed (an unlink), and one it adds is moved from the `PERSON`
//!   whose identity gave it up, or written when no `PERSON` carries it (a
//!   link); one another patient keeps stays there, until the Registry states it
//!   for one of the two alone ([`number`], #8857);
//! - a **delete** removes every patient identifier of the `PERSON`.
//!
//! An identifier of the clinical domain, `[pixm] assigning_authority`, is no
//! patient identifier: it is the pseudonym an EHR names its patient by, and a
//! record subject of the `PERSON` (#8337). An announced identity with a
//! pseudonym no `PERSON` declares gets its `PERSON` made, with the identifiers
//! the message carries, and one with none gets none: a `PERSON` is kept only
//! for a patient somebody registered for this store. A pseudonym another
//! identity's `PERSON` declares refuses the message and is never moved, but by
//! a merge and its undoing.
//!
//! What the message says of who the patient is, is dropped, but
//! for the name, the date of birth and the sex where `[pix] demographics` has
//! them written into a `PERSON` that holds none.
//!
//! A change that would merge, undo a merge or move an identifier is worked in only
//! as the Registry states the patient when it is applied (`confirm`, ITI-78), so
//! what was decided last holds, whichever message arrives last (#8392).
//!
//! An identity is bound to a `PERSON` that is nobody's or its own, never to another
//! patient's (`owner`): the `PERSON` names the records of its patient, so a
//! shared one would open them by the other's identifier. Where one of nobody carries
//! an identifier the message does not explain, the Registry is asked whose that is
//! (`holders`). One an earlier release left to two patients is closed at the start
//! and looked for again every few minutes ([`shared`]).
//!
//! A feed that stood still is made up for by reading every tied patient back
//! ([`read_back`], ITI-78): a state that differs is stored as a message and
//! applied as every other one, and [`standing`] says how far it is (#8342).
//!
//! The Registry is the authority on identity; FerroEHR keeps its clinical
//! records and the record subjects that link them. PMIR leaves the Consumer's
//! handling to "its application capabilities" (§2:3.93.4.1.3), so every rule
//! here is our own design.

pub mod apply;
pub mod approval;
pub mod ask;
pub mod closed;
pub mod config;
pub mod end_claims;
pub mod health;
pub mod in_doubt;
pub mod left_out;
pub mod merged;
pub mod not_on_copy;
pub mod number;
pub mod operator;
pub mod read_back;
pub mod receive;
pub mod shared;
pub mod shown;
pub mod standing;
pub mod subscribe;
pub mod undone;

pub(crate) mod body;
mod claim_ended;
mod confirm;
pub mod confirmed;
pub(in crate::service) mod demographics;
mod holders;
mod leaving;
mod overtaken;
mod owner;
mod plan;
mod question;
mod waiting;

use std::fmt;

use serde::{Deserialize, Serialize};

impl crate::service::FerroEhrService {
    /// This service writing a patient identifier the PMIR feed links with
    /// the `DV_IDENTIFIER.type` its domain's `[[pix.identifier_domain]]`
    /// entry names.
    #[must_use]
    pub fn with_pmir_identifier_domains(mut self, domains: &[config::IdentifierDomain]) -> Self {
        self.pmir_domains = std::sync::Arc::new(
            domains
                .iter()
                .map(|domain| {
                    (
                        domain.system.trim().to_owned(),
                        domain.identifier_type.trim().to_owned(),
                    )
                })
                .collect(),
        );
        self
    }

    /// The domains whose configured `DV_IDENTIFIER` type is that of a sign-in at the
    /// patient identifier path, sorted: the feed writes no number of theirs.
    #[must_use]
    pub fn pmir_sign_in_domains(&self) -> std::collections::BTreeSet<&str> {
        let types = self.binding.sign_in_types();
        self.pmir_domains
            .iter()
            .filter(|(_, kind)| types.contains(kind))
            .map(|(domain, _)| domain.as_str())
            .collect()
    }
}

/// The client an ITI-93 message was authenticated as: the issuer and
/// `client_id` of its access token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedSender {
    /// The token's issuer.
    pub issuer: String,
    /// The token's `client_id`.
    pub client_id: String,
}

/// The kind of change one history entry reports (§2:3.93.4.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ChangeKind {
    /// A Patient Master Identity was created.
    Create,
    /// It was updated.
    Update,
    /// It was deleted.
    Delete,
    /// It was merged into another (§2:3.93.4.1.2.4).
    Merge,
    /// No change: the Registry had no answer when it was read back (ITI-78).
    Unanswered,
    /// No change: an administrator approved what waits for the patient, and the Registry
    /// is asked what it states of them.
    Approved,
}

/// One business identifier: its assigning authority and its value.
///
/// `Debug` shows the system and never the value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Identifier {
    /// `Identifier.system`, the identifier's domain and the `DV_IDENTIFIER`
    /// issuer a patient `PERSON` carries it under.
    pub(crate) system: String,
    /// `Identifier.value`.
    pub(crate) value: String,
}

impl fmt::Debug for Identifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identifier")
            .field("system", &self.system)
            .finish_non_exhaustive()
    }
}

/// One change of a received message, as it is stored until applied.
///
/// `Debug` shows the kind and the shape, never an id or an identifier.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FeedEvent {
    /// What happened.
    pub(crate) kind: ChangeKind,
    /// The Registry's `Patient.id`.
    pub(crate) id: String,
    /// The business identifiers the `Patient` carries now, each with a
    /// system; empty for a delete.
    pub(crate) identifiers: Vec<Identifier>,
    /// The pseudonyms of the clinical domain the `Patient` carries, its own and
    /// those of the persons merged into it.
    #[serde(default)]
    pub(crate) pseudonyms: Vec<Identifier>,
    /// What the `Patient` says of the pseudonyms it can be of whose patient the Registry
    /// changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) questions: Vec<question::Question>,
    /// Who the `Patient` says the patient is, kept with a pseudonym alone and
    /// under `[pix] demographics`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) demographics: Option<demographics::Demographics>,
    /// `Patient.active` as the message states it; `None` when the message
    /// does not state it.
    pub(crate) active: Option<bool>,
    /// The surviving `Patient.id` a `replaced-by` link names.
    pub(crate) replaced_by: Option<String>,
}

impl FeedEvent {
    /// The mark that the Registry had no answer for the patient `id`.
    pub(crate) fn unanswered(id: String) -> Self {
        Self {
            kind: ChangeKind::Unanswered,
            id,
            identifiers: Vec::new(),
            pseudonyms: Vec::new(),
            questions: Vec::new(),
            demographics: None,
            active: None,
            replaced_by: None,
        }
    }

    /// Whether it states its patient in use and merged into nobody, which undoes a
    /// merge that stands.
    pub(crate) fn stands_alone(&self) -> bool {
        matches!(self.kind, ChangeKind::Create | ChangeKind::Update)
            && self.active == Some(true)
            && self.replaced_by.is_none()
    }
}

impl fmt::Debug for FeedEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FeedEvent")
            .field("kind", &self.kind)
            .field("identifiers", &self.identifiers.len())
            .field("pseudonyms", &self.pseudonyms.len())
            .field("questions", &self.questions.len())
            .field("demographics", &self.demographics)
            .field("active", &self.active)
            .field("replaced", &self.replaced_by.is_some())
            .finish_non_exhaustive()
    }
}

/// Why a stored message is refused when it is applied: a fixed text naming
/// no value, which the message row and the log carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// A message about a merged identity states neither its merge (`active`
    /// false, `replaced-by` the survivor) nor its revert (`active` true, no
    /// `replaced-by` link).
    #[error("a message about a merged identity states neither its merge nor its revert")]
    MergedStateMissing,
    /// More than one `PERSON` carries the identifiers of one identity, or
    /// identities of more than one patient are bound to one `PERSON`, or the one
    /// found carries an identifier of another patient.
    #[error("one identity has more than one PERSON, or one PERSON more than one patient")]
    Ambiguous,
    /// An identifier the announcement adds is on a `PERSON` of nobody the Registry
    /// named, which stays as it is. What else the message says is worked in.
    #[error("an announced identifier is on a PERSON of no patient the Registry named")]
    Contested,
    /// Something the message says is not for the feed to write ([`LeftOut`]). What else
    /// it says is worked in.
    #[error("the message says something the feed may not write")]
    ProtectedPerson,
    /// A merge names a survivor the store holds no identity of, or that is
    /// itself merged.
    #[error("a merge names a survivor that is unknown or itself merged")]
    Survivor,
    /// A record subject the message moves, or an identifier it announces, has
    /// no `PERSON` to hold it: the one it goes to is deleted or cannot carry
    /// it, or the one it comes back from no longer declares it.
    #[error("a record subject or an identifier has no live PERSON to hold it")]
    NoHolder,
    /// A linked identifier's domain has no `DV_IDENTIFIER` type: no
    /// `[[pix.identifier_domain]]` entry names it and the patient `PERSON`s
    /// carry it with none or more than one.
    #[error("a linked identifier's domain has no DV_IDENTIFIER type")]
    UnknownDomainType,
    /// An identifier of the clinical domain is no pseudonym the `[privacy]`
    /// subject rule admits.
    #[error("an identifier of the clinical domain is no pseudonym")]
    NotPseudonymous,
    /// A pseudonym the message announces is declared by the `PERSON` of another
    /// identity, or the `PERSON` of the announced identifiers declares one the
    /// message does not announce.
    #[error("an announced pseudonym belongs to another PERSON")]
    PseudonymHeld,
    /// The patient mapping names no place for a pseudonym in the `PERSON`.
    #[error("[authz.party_binding.patient] names no record_subject path the PERSON has")]
    Unmapped,
    /// The Registry had no answer for the patients the message names when they
    /// were read back, which proves neither a merge nor a removal.
    #[error("the Patient Identity Registry had no answer for a tied patient")]
    Unanswered,
    /// What an administrator approved is no longer what they were shown: a record, a number
    /// or somebody who reaches the records came or went since. It waits on.
    #[error("what was approved has changed since it was shown")]
    ApprovalOutdated,
    /// The contribution the message makes does not commit.
    #[error("the contribution the message makes is refused by the commit checks")]
    Commit,
}

/// What the feed leaves out of a `PERSON` it may not write whole (#8867).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeftOut {
    /// A number whose domain has the `DV_IDENTIFIER` type of a sign-in.
    SignIn,
    /// Everything said of a policy party.
    PolicyParty,
    /// A pseudonym the Registry says is another patient's.
    Pseudonym,
}

impl LeftOut {
    /// The code stored on the message row.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::SignIn => "sign-in",
            Self::PolicyParty => "policy-party",
            Self::Pseudonym => "pseudonym",
        }
    }
}

impl Refusal {
    /// The code stored on the message row.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::MergedStateMissing => "merged-state-missing",
            Self::Ambiguous => "ambiguous",
            Self::Contested => "contested",
            Self::ProtectedPerson => "protected-person",
            Self::Survivor => "survivor",
            Self::NoHolder => "no-holder",
            Self::UnknownDomainType => "unknown-domain-type",
            Self::NotPseudonymous => "not-pseudonymous",
            Self::PseudonymHeld => "pseudonym-held",
            Self::Unmapped => "unmapped",
            Self::Unanswered => "unanswered",
            Self::ApprovalOutdated => "approval-outdated",
            Self::Commit => "commit",
        }
    }
}
