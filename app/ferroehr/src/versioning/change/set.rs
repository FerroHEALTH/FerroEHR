// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A CONTRIBUTION of COMPOSITION members written in one guarded statement
//! (#6256): every member is resolved, signed and decomposed first, on the
//! placement its set's gate read found, and the CONTRIBUTION, every audit,
//! version, head and node row and the outbox row are written by one
//! statement that writes nothing unless what the gate read judged still
//! holds. One instant, the gate read's, stamps the whole set (RM common
//! master06 §Committal and Audits). No openEHR spec governs statement
//! batching: our own design.

use crate::system_log::reservation::Recording;
use sqlx::PgConnection;
use uuid::Uuid;

use super::prepared::{Prepared, prepare};
use super::{Change, Committed, CommittedContribution, project, resolve_change};
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::ehr::access_projection::AccessCommit;
use crate::storage::version_repo::guarded::{Guard, SetHead, SetMember, commit_set};
use crate::storage::version_repo::placement::Placement;
use crate::versioning::audit::AuditInput;
use crate::versioning::{SigningCtx, restriction};

impl CommittedContribution {
    /// The `OBJECT_VERSION_ID` of the last version of `vo_id` the CONTRIBUTION
    /// landed; `None` when it wrote none.
    #[must_use]
    pub fn version_uid_of(&self, vo_id: VoId) -> Option<String> {
        self.versions
            .iter()
            .rfind(|version| version.vo_id == vo_id)
            .map(Committed::version_uid)
    }
}

/// Where the changes of a commit stand in the request that lists them, which
/// their refusals name; none for a commit no request lists.
///
/// A CONTRIBUTION lists its attestations among its versions and commits them
/// after, so a change stands as many places on as attestations precede it.
#[derive(Debug, Default)]
pub(crate) struct Listed {
    /// The places of the attestations, ascending; `None` when no request lists
    /// the changes.
    attested: Option<Vec<usize>>,
}

impl Listed {
    /// The changes of a CONTRIBUTION with attestations at the places
    /// `attested`, ascending.
    pub(crate) fn beside(attested: Vec<usize>) -> Self {
        Self {
            attested: Some(attested),
        }
    }

    /// The place in the request of the change committed as the `at`th.
    pub(crate) fn place(&self, at: usize) -> Option<usize> {
        let attested = self.attested.as_deref()?;
        Some(attested.iter().fold(at, |place, other| {
            place.saturating_add(usize::from(*other <= place))
        }))
    }
}

/// One COMPOSITION member of a guarded CONTRIBUTION, with what its set's gate
/// read found of its object.
pub(crate) struct Member {
    /// The version's own `commit_audit`.
    pub(crate) audit: AuditInput,
    /// What the member commits.
    pub(crate) change: Change,
    /// The object's latest version and next ordinal (none for a create).
    pub(crate) placement: Option<Placement>,
    /// The object's head ordinal, which the statement requires unchanged.
    pub(crate) head: Option<i32>,
    /// What the gate read found of the EHR's and the object's marks.
    pub(crate) known: restriction::Known,
    /// What the version a logical delete deletes holds.
    pub(crate) deleted: Option<crate::system_log::categories::ContentIds>,
}

/// The CONTRIBUTION a guarded set writes.
pub(crate) struct Set<'a> {
    /// The owning EHR.
    pub(crate) ehr_id: EhrId,
    /// The client-supplied uid; `None` mints one.
    pub(crate) supplied_uid: Option<Uuid>,
    /// The CONTRIBUTION's own audit.
    pub(crate) audit: &'a AuditInput,
    /// The one instant the set is committed at, the gate read's `now()`.
    pub(crate) now: jiff::Timestamp,
    /// The policy and definition revisions the decision rested on.
    pub(crate) guard: Guard,
}

/// A guarded CONTRIBUTION resolved, signed and decomposed, before its one
/// statement: the caller writes its audit records under a reservation in
/// between (#6256).
pub(crate) struct ReadySet<'a> {
    /// The CONTRIBUTION uid.
    uid: Uuid,
    /// What the CONTRIBUTION is written under.
    set: Set<'a>,
    /// Each member signed and decomposed, with its projection and head.
    prepared: Vec<(Prepared, Option<AccessCommit>, Option<i32>)>,
    /// Each member's own `commit_audit`.
    audits: Vec<AuditInput>,
}

/// Resolve, sign and decompose `set` and its `members` on `conn`, writing
/// nothing.
///
/// A refusal names its member by the place `listed` gives it.
///
/// # Errors
/// The per-member resolution refusals (restriction, lifecycle, content, the
/// access evaluator), the signing and decomposition errors, and the party
/// reference refusals.
pub(crate) async fn prepare_guarded_set<'a>(
    conn: &mut PgConnection,
    set: Set<'a>,
    (members, listed): (Vec<Member>, &Listed),
    ctx: &SigningCtx<'_>,
) -> Result<ReadySet<'a>, ServiceError> {
    let uid = set.supplied_uid.unwrap_or_else(|| ctx.stamp.mint());
    let mut audits = Vec::with_capacity(members.len());
    let mut prepared = Vec::with_capacity(members.len());
    let mut references = Vec::new();
    for (index, member) in members.into_iter().enumerate() {
        let place = listed.place(index);
        let known = restriction::Known {
            now: Some(set.now),
            ..member.known
        };
        let (mut resolved, access) = Box::pin(resolve_change(
            conn,
            (Some(set.ehr_id), ctx),
            &known,
            member.placement.into(),
            member.change,
        ))
        .await
        .map_err(|error| error.at_place(place))?;
        references.extend(
            std::mem::take(&mut resolved.party_refs)
                .into_iter()
                .map(|r| (Some(place.unwrap_or(index)), r)),
        );
        let mut ready =
            prepare(ctx, &member.audit, uid, resolved).map_err(|error| error.at_place(place))?;
        ready.committed.deleted = member.deleted;
        prepared.push((ready, access, member.head));
        audits.push(member.audit);
    }
    // NOTE: our own design (#6256), a COMPOSITION references parties outside its set, so
    // they are checked before the statement writes it.
    crate::versioning::party_refs::check(conn, &references).await?;
    Ok(ReadySet {
        uid,
        set,
        prepared,
        audits,
    })
}

impl ReadySet<'_> {
    /// The CONTRIBUTION uid the set commits.
    pub(crate) fn id(&self) -> Uuid {
        self.uid
    }

    /// The versions the set commits, as its response and its audit records
    /// name them.
    pub(crate) fn versions(&self) -> impl Iterator<Item = &Committed> {
        self.prepared.iter().map(|(ready, _, _)| &ready.committed)
    }

    /// Whether a member or an audit writes rows after the statement, which a
    /// transaction then holds with it.
    pub(crate) fn needs_transaction(&self, ctx: &SigningCtx<'_>) -> bool {
        ctx.access_delay.is_some()
            || self.set.audit.states_whole()
            || self.audits.iter().any(AuditInput::states_whole)
            || self
                .prepared
                .iter()
                .any(|(ready, access, _)| ready.writes_after() || access.is_some())
    }

    /// Write the set on `conn` in its one guarded statement, inserting
    /// `reservation`, the reservation of the records the caller holds,
    /// beside its rows.
    ///
    /// # Errors
    /// The [`commit_set`] errors: a moved requirement, a CONTRIBUTION uid in
    /// use, and a version key a concurrent commit took first; the storage
    /// errors of what follows the statement.
    pub(crate) async fn commit(
        self,
        conn: &mut PgConnection,
        ctx: &SigningCtx<'_>,
        recording: Recording,
    ) -> Result<CommittedContribution, ServiceError> {
        let Self {
            uid,
            set,
            prepared,
            audits,
        } = self;
        let mut rows = Vec::with_capacity(prepared.len());
        for ((ready, _, head), audit) in prepared.iter().zip(&audits) {
            rows.push(SetMember {
                audit: audit.row(ctx.audit_shares),
                version: ready.folded(),
                expected_head: *head,
            });
        }
        let outbox = ctx.outbox_enabled.then(|| {
            let versions: Vec<_> = prepared
                .iter()
                .map(|(ready, _, _)| ready.committed.envelope_entry())
                .collect();
            crate::storage::version_repo::commit::outbox_envelope(
                uid,
                Some(set.ehr_id),
                set.now,
                &versions,
            )
        });
        let head = SetHead {
            id: uid,
            ehr_id: set.ehr_id,
            audit: set.audit.row(ctx.audit_shares),
            time_committed: set.now,
        };
        let guard = Guard {
            outbox,
            reservation: recording.reservation,
            intake: recording.intake,
            ..set.guard
        };
        let time_committed = commit_set(conn, head, &rows, &guard).await?;
        drop(rows);
        let mut versions: Vec<Committed> = Vec::with_capacity(prepared.len());
        for (ready, access, _) in prepared {
            if ready.has_more() {
                ready.finish(conn).await?;
            }
            Box::pin(project::committed(
                conn,
                ctx,
                Some(set.ehr_id),
                &ready.committed,
                None,
                access,
                crate::party_binding::store::Held::default(),
            ))
            .await?;
            versions.push(ready.committed);
        }
        Ok(CommittedContribution {
            id: uid,
            time_committed,
            versions,
            uncovering: Vec::new(),
            in_doubt_since: None,
        })
    }
}
