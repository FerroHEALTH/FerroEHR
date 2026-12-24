// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A write the CDR refused although it committed it before.
//!
//! The CDR client sends a `PUT` or `DELETE` again after a `5xx` or a lost
//! connection (RFC 9110 §9.2.2). When the first one committed and only its
//! answer was lost, the repeat names a version that is no longer the latest
//! and is refused. The revision history then shows one commit of the user
//! right after the version they replaced, of the change type and with the
//! reason they gave, and that version holds what they sent, in the state they
//! sent it in. No specification governs this: our own design. Anything less
//! than that is answered as the refusal it is.
//!
//! What was sent is built from the version the page names and never from the
//! latest one, which would make another save look like this one.

use axum::Extension;
use ferrohealth_session::record::Held;
use http::StatusCode;
use laravel::prelude::*;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_rm::v1_2::common::directory::folder::Folder;
use openehr_rm::v1_2::common::generic::audit_details::AuditDetails;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use openehr_term::codes::{AuditChangeType, VersionLifecycleState};

use crate::cdr::CdrError;
use crate::cdr::contribute::{Committer, Provider};
use crate::cdr::lifecycle::Stored;
use crate::cdr::parties::text_of;
use crate::views::user::Signed;

/// What a handler that names the version it replaces takes of the request:
/// the user's credential, their session and the provider they sign in at.
pub type Writer = (Signed, Extension<Held>, Inject<Provider>);

/// Who commits: the login of the live session of `held` at `provider`, or
/// the name of its CDR account.
pub(super) fn committer(held: &Held, provider: &Provider) -> Option<Committer> {
    let Held::SignedIn(session) = held else {
        return None;
    };
    match (session.subject(), &provider.0) {
        (Some(subject), Some(issuer)) => Some(Committer::Login {
            issuer: issuer.clone(),
            subject: subject.to_owned(),
        }),
        _ => session
            .operator()
            .map(|name| Committer::Account(name.to_owned())),
    }
}

/// Content a version holds, whose `uid` the CDR sets to the version's own.
pub(super) trait Content: Clone + PartialEq {
    /// Takes the `uid` out of the content.
    fn take_uid(&mut self) -> Option<UidBasedId>;
}

/// Implements [`Content`] for the classes that carry their `uid` themselves.
macro_rules! content {
    ($($class:ty),+) => {
        $(impl Content for $class {
            fn take_uid(&mut self) -> Option<UidBasedId> {
                self.uid.take()
            }
        })+
    };
}

content!(Composition, EhrStatus, EhrAccess, Folder, PartyRelationship);

impl Content for Party {
    fn take_uid(&mut self) -> Option<UidBasedId> {
        match self {
            Self::Agent(agent) => agent.uid.take(),
            Self::Group(group) => group.uid.take(),
            Self::Organisation(organisation) => organisation.uid.take(),
            Self::Person(person) => person.uid.take(),
            Self::Role(role) => role.uid.take(),
        }
    }
}

/// Content in the lifecycle state of the version that holds it.
///
/// The same content saved in another state is another save, a draft and a
/// finished version of one text among them.
#[derive(Clone, PartialEq)]
pub(super) struct InState<T> {
    /// The content.
    content: T,
    /// The state (RM 1.2.0 common, "Version Lifecycle").
    state: VersionLifecycleState,
}

impl<T: Content> InState<T> {
    /// `content` as a write in `state` sends it.
    pub(super) fn sent(content: &T, state: VersionLifecycleState) -> Self {
        Self {
            content: content.clone(),
            state,
        }
    }

    /// The content.
    pub(super) const fn content(&self) -> &T {
        &self.content
    }

    /// The state.
    pub(super) const fn state(&self) -> VersionLifecycleState {
        self.state
    }

    /// What a version holds.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for a version without content or in no
    /// known state.
    pub(super) fn held(version: Stored<T>) -> Result<Self, CdrError> {
        match (version.content, version.state) {
            (Some(content), Some(state)) => Ok(Self { content, state }),
            _ => Err(CdrError::Shape),
        }
    }
}

impl<T: Content> Content for InState<T> {
    fn take_uid(&mut self) -> Option<UidBasedId> {
        self.content.take_uid()
    }
}

/// A write that names the version it replaces.
pub(super) struct Attempt<'a> {
    /// Who sent it; `None` for a session that names no user.
    pub(super) by: Option<Committer>,
    /// The id of the version it replaces.
    pub(super) replaces: &'a str,
    /// The change type of its audit.
    pub(super) change: AuditChangeType,
    /// The reason its audit gives; `None` for a write that sends none, whose
    /// audit the CDR words itself.
    pub(super) reason: Option<&'a str>,
}

impl Attempt<'_> {
    /// The id of the version that holds `sent` although the CDR answered the
    /// write with `refusal`: the user's own commit, the only one after the
    /// version it replaced, read back with the content sent. `None` when the
    /// CDR does not show it.
    ///
    /// `history` reads the revision history and `read` the version it names
    /// newest; neither runs for a refusal that names no newer version.
    pub(super) async fn landed<T, H, R, F>(
        &self,
        refusal: &CdrError,
        sent: &T,
        history: H,
        read: R,
    ) -> Option<String>
    where
        T: Content,
        H: Future<Output = Result<RevisionHistory, CdrError>>,
        R: FnOnce(String) -> F,
        F: Future<Output = Result<T, CdrError>>,
    {
        if !matches!(
            refusal.refused(),
            Some(StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED)
        ) {
            return None;
        }
        let history = answered(history.await)?;
        let version = self.next(&history)?;
        let mut held = answered(read(version.to_owned()).await)?;
        let mut sent = sent.clone();
        sent.take_uid();
        let same = held.take_uid().is_some_and(|uid| uid.value() == version) && held == sent;
        same.then(|| version.to_owned())
    }

    /// Whether the user's own removal is what the CDR holds, although it
    /// answered the write with `refusal`: a `400` too, which is how it
    /// refuses to remove what is removed already.
    pub(super) async fn removed(
        &self,
        refusal: &CdrError,
        history: impl Future<Output = Result<RevisionHistory, CdrError>>,
    ) -> bool {
        if !matches!(
            refusal.refused(),
            Some(StatusCode::BAD_REQUEST | StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED)
        ) {
            return false;
        }
        self.recorded(history).await
    }

    /// Whether `history` ends in this write.
    pub(super) async fn recorded(
        &self,
        history: impl Future<Output = Result<RevisionHistory, CdrError>>,
    ) -> bool {
        answered(history.await).is_some_and(|history| self.next(&history).is_some())
    }

    /// The newest version of `history`, when the user committed it right
    /// after the version the write replaces, of its change type and with its
    /// reason.
    fn next<'h>(&self, history: &'h RevisionHistory) -> Option<&'h str> {
        // NOTE: RM 1.2.0 common, REVISION_HISTORY.items: in most-recent-last order.
        let mut newest_first = history.items.iter().rev();
        let newest = newest_first.next()?;
        let before = newest_first.next()?;
        // NOTE: RM 1.2.0 common, REVISION_HISTORY_ITEM.audits: the commit audit, then attestations.
        let (by, change, description) = match newest.audits.first()? {
            AuditDetails::AuditDetails(audit) => {
                (&audit.committer, &audit.change_type, &audit.description)
            }
            AuditDetails::Attestation(audit) => {
                (&audit.committer, &audit.change_type, &audit.description)
            }
        };
        let own = before.version_id.value() == self.replaces
            && self.by.as_ref().is_some_and(|user| user.is(by))
            && change.defining_code.code_string == self.change.code()
            && self
                .reason
                .is_none_or(|reason| description.as_deref().map(text_of) == Some(reason));
        own.then(|| newest.version_id.value())
    }
}

/// What a read answered, `None` for one that failed: the refusal of the write
/// then stands.
fn answered<T>(read: Result<T, CdrError>) -> Option<T> {
    match read {
        Ok(value) => Some(value),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "a refused write", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            None
        }
    }
}
