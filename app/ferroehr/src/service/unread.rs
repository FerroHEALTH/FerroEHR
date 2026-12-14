// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A COMPOSITION write judged on this replica's copies alone, with no gate
//! read (#7658).
//!
//! The write takes the EHR's access verdict, the policy and definition
//! revisions and the party copies the request decided on as they stand, and
//! its one guarded statement requires the store to hold what they held: the
//! EHR modifiable and unrestricted, the revisions and the EHR's settings
//! revision unmoved, and the party store's revisions proving the copies
//! current. A statement that finds anything moved writes nothing, and the run
//! is dropped and runs again on the path that reads the store first
//! (`policy_register::observed::run_again`), so every refusal is that path's.
//! No openEHR spec governs how a commit is run against the database: our own
//! design.

use crate::error::ServiceError;
use crate::ids::EhrId;
use crate::party_binding::request;
use crate::service::FerroEhrService;
use crate::storage::access_projection::Revision;
use crate::storage::ehr_repo::Restriction;
use crate::storage::version_repo::guarded::{Guard, Unread};
use crate::versioning::Kind;
use crate::versioning::audit::AuditInput;
use crate::versioning::body::Body;
use crate::versioning::change::{Change, Write, WriteEnvelope};

/// What a write judged on the copies alone commits on: its guard, the
/// restriction its access gates take as read, and its commit instant.
#[derive(Debug)]
pub(in crate::service) struct Judged {
    /// The guard, requiring of the store what the copies held.
    pub(in crate::service) guard: Guard,
    /// The EHR as the request's verdict judged it: unrestricted, at the
    /// settings revision the verdict was judged on.
    pub(in crate::service) restriction: Restriction,
    /// The commit instant, read off this replica's clock at the microsecond
    /// precision `timestamptz` stores, so the instant the version is built
    /// and signed at is the one the store keeps.
    pub(in crate::service) now: jiff::Timestamp,
}

impl Judged {
    /// The create of `composition` in `ehr_id` under `audit` and `envelope`,
    /// as judged.
    pub(in crate::service) fn create(
        self,
        ehr_id: EhrId,
        (composition, audit, envelope): (Body, AuditInput, WriteEnvelope),
    ) -> Write {
        let template_id = composition.template_id().map(str::to_owned);
        Write::new(
            Some(ehr_id),
            Change::create(Kind::Composition, composition, template_id, envelope),
            audit,
        )
        .at(self.now)
        .gated(self.restriction)
        .guarded(self.guard)
    }
}

impl FerroEhrService {
    /// How a COMPOSITION create in `ehr_id` is judged on the copies alone,
    /// when it refuses nothing ahead of its store's facts and holds no
    /// transaction (`plain`); `None` where it reads a gate read: outside a run
    /// that may run again, a request with no verdict of the EHR, or party
    /// copies no statement can prove.
    ///
    /// # Errors
    /// `access-refreshing` when a statement of the run read the party store's
    /// revisions and the copies did not hold them, or this replica holds no
    /// fence key, as a gate read's judge answers.
    pub(in crate::service) fn judged_unread(
        &self,
        ehr_id: EhrId,
        plain: bool,
    ) -> Result<Option<Judged>, ServiceError> {
        if !plain
            || !crate::policy_register::observed::may_judge_unread()
            || self.signing_ctx().access_delay.is_some()
        {
            return Ok(None);
        }
        let ride = match request::unread::unread() {
            request::unread::Unread::Outside => None,
            request::unread::Unread::Read => {
                if !request::write_held() {
                    return Err(ServiceError::access_refreshing());
                }
                None
            }
            request::unread::Unread::Proof(proof) => Some(proof),
            request::unread::Unread::Unproven => return Ok(None),
        };
        let (settings, revision) = match crate::access_eval::condition::current() {
            None => (None, Revision::default()),
            Some(access) => match access.judgement(ehr_id) {
                Some(judged) => (
                    Some(judged.entry.revision.json()),
                    judged.entry.revision.clone(),
                ),
                None => return Ok(None),
            },
        };
        let fence = match ride {
            Some(_) => Some(self.fenced_at_own()?),
            None => None,
        };
        let (policy, definitions) = self.copies_revisions();
        Ok(Some(Judged {
            guard: Guard {
                policy: Some(policy),
                definitions: Some(definitions),
                unread: Some(Box::new(Unread {
                    settings,
                    ride,
                    fence,
                })),
                ..Guard::default()
            },
            restriction: Some((false, revision)),
            now: jiff::Timestamp::from_microsecond(jiff::Timestamp::now().as_microsecond())
                .map_err(|e| ServiceError::internal("read this replica's clock", e))?,
        }))
    }
}
