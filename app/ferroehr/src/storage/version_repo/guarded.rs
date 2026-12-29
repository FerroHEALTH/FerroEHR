// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The guarded commit of a COMPOSITION write (#6256).
//!
//! The statement writes nothing unless what the write's gate read judged
//! still holds, and names which requirement moved when it writes nothing. No
//! openEHR spec governs
//! the SQL: our own design; the concepts the requirements keep are RM ehr
//! master04 §EHR Active Status and RM common master06 §The 'Virtual Version
//! Tree'.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): stored canonical fragments — a typed \
              round-trip drops forward-compatible keys (the openEHR release strategy: minors are compatible supersets)"
)]

use serde_json::Value;

use super::audit_shared::SharedPlan;
use crate::access_log::intake::beside::BesideForm;
use crate::db::server_version::FindOrStore;
use crate::storage::error::StorageError;
use crate::storage::version_repo::stated;

pub(super) mod text;

/// What a guarded commit ([`super::commit::Folded::Guarded`]) still requires when it runs:
/// the facts its gate read judged the write on.
///
/// Every field is optional, so a writer names the ones it sets and takes the
/// rest from [`Guard::default`].
#[derive(Debug, Clone, Default)]
pub struct Guard {
    /// The object's head ordinal the write was placed after (`None` for a
    /// create, whose object has no head yet).
    pub expected_head: Option<i32>,
    /// The policy revision the gate read returned.
    pub policy: Option<i64>,
    /// The definition revision the gate read returned.
    pub definitions: Option<i64>,
    /// The event outbox envelope, when eventing is enabled.
    pub outbox: Option<Value>,
    /// The reservation of the audit records the write holds, inserted beside
    /// its rows so it commits with them or not at all (#5762); `None` when
    /// nothing is held.
    pub reservation: Option<uuid::Uuid>,
    /// The promoted `ehr` columns an `EHR_STATUS` commit writes beside its
    /// version (#6257); `None` for any other write.
    pub status: Option<Box<StatusSync>>,
    /// What a directory write requires of the EHR's directory slot (#6337);
    /// `None` for any other write.
    pub directory: Option<DirectorySlot>,
    /// What a party commit's statement takes and writes beside its version
    /// (#6257); `None` for a write in the clinical domain.
    pub party: Option<Box<PartySync>>,
    /// The fence revision and party digests the write's decision rested on,
    /// whose access fences a clinical statement reads and requires no higher
    /// (#6851); `None` where the request decided on no party copy.
    pub fence: Option<Box<super::fence::FenceHeld>>,
    /// The `ehr` row an EHR create inserts in its statement (#6836); `None`
    /// for a write into an existing EHR.
    pub ehr: Option<Box<super::ehr_create::NewEhr>>,
    /// The access-log entries the statement writes beside its CONTRIBUTION
    /// in place of a reservation, so one commit makes the write and its
    /// record durable (#7557); `None` when the records are held or none are
    /// due.
    pub intake: Option<std::sync::Arc<crate::access_log::intake::beside::BesideIntake>>,
    /// What a write judged on this replica's copies alone, with no gate read,
    /// requires of the store beside the rest (#7658); `None` for a write a
    /// gate read judged.
    pub unread: Option<Box<Unread>>,
}

/// What a COMPOSITION write judged on this replica's copies alone requires
/// of the store, read by its guarded statement in place of a gate read
/// (#7658).
#[derive(Debug, Clone, Default)]
pub struct Unread {
    /// The settings revision of the EHR its access verdict was judged on, as
    /// `access_revision_of` renders it; `None` where no verdict judged it.
    pub settings: Option<String>,
    /// What the party store's revisions must prove of the copies its
    /// decision rested on; `None` where a statement read them already or it
    /// rested on none.
    pub ride: Option<crate::party_binding::request::unread::RideProof>,
    /// The fences read at the statement's own snapshot, which proves the
    /// copies held at it ([`Self::ride`]); `None` without that proof, where
    /// [`Guard::fence`] holds them.
    pub fence: Option<OwnFence>,
}

/// The fences a write that proves its copies held at its statement's own
/// snapshot reads at that snapshot (#7658).
#[derive(Debug, Clone)]
pub struct OwnFence {
    /// The digests of the parties its decision read the copies by.
    pub keys: Vec<[u8; crate::party_binding::fence::DIGEST]>,
    /// The party store's fence epoch the digests were taken in.
    pub epoch: i64,
}

impl Unread {
    /// `query` with the placeholders of `text::unread_held` bound.
    fn bind<'q>(
        &'q self,
        query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
        let ride = self.ride.as_ref();
        query
            .bind(self.settings.as_deref())
            .bind(ride.and_then(|ride| ride.held.as_deref()))
            .bind(ride.and_then(|ride| ride.grants_below))
            .bind(ride.is_some_and(|ride| ride.facts))
            .bind(ride.and_then(|ride| ride.bindings_below))
            .bind(ride.is_some())
            .bind(self.fence.as_ref().map(|fence| &fence.keys))
            .bind(self.fence.as_ref().map(|fence| fence.epoch))
    }
}

impl Guard {
    /// The form of the intake the statement carries on the server `conn`
    /// reached, `None` when it carries none.
    pub(super) fn intake_form(&self, conn: &sqlx::PgConnection) -> Option<BesideForm> {
        self.intake.as_ref().map(|intake| intake.form(conn))
    }

    /// `query` with the leading placeholders bound: the fence check's, the
    /// intake's, then an unread write's.
    pub(super) fn bind_leading<'q>(
        &'q self,
        query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
        let query = super::fence::bind(query, self.fence.as_deref());
        let query = match &self.intake {
            Some(intake) => intake.bind(query),
            None => query,
        };
        match &self.unread {
            Some(unread) => unread.bind(query),
            None => query,
        }
    }
}

/// What a directory write's guarded statement requires of the EHR's
/// directory slot, and whether the write adds a hierarchy.
///
/// The slot is `EHR.directory`, `folders[1]` (RM ehr master04 §Folders,
/// invariant `Directory_in_folders`), as the write's gate read found it.
#[derive(Debug, Clone, Copy)]
pub struct DirectorySlot {
    /// The highest rank in `EHR.folders`, `0` when the EHR has none, required
    /// unchanged: a hierarchy another write added since raises it (#6337).
    pub highest: i32,
    /// The slot's object and its head ordinal, required unchanged: a write
    /// that brought a deleted directory back moved it (#6337); `None` when
    /// the EHR has no hierarchy, or when the write's own target is the slot,
    /// whose head [`Guard::expected_head`] already requires.
    pub tip: Option<(uuid::Uuid, Option<i32>)>,
    /// Whether the version is a new hierarchy, which joins `EHR.folders` in
    /// the same statement at the rank after `highest` (#6257, #6318).
    pub new: bool,
}

/// What a party commit's guarded statement takes and writes beside its
/// version, in the party domain, which holds no `ehr` row and no policy
/// revision (#6257).
#[derive(Debug, Clone)]
pub struct PartySync {
    /// Whether the statement takes the commit side of the key-space fill
    /// gate, held to the end of the commit's transaction, before it writes.
    pub key_space: bool,
    /// The parties the version names as relationship targets, whose reverse
    /// index the statement brings to the version; `None` leaves the index to
    /// the caller.
    pub reverse: Option<Vec<uuid::Uuid>>,
    /// What the gate read found of the versions before the commit, which the
    /// binding hooks read in place of their own reads.
    pub prior: super::gate::Prior,
}

/// What a guarded statement ([`text::statement`]) writes beside its version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Beside {
    /// Nothing.
    Nothing,
    /// The promoted `ehr` columns of an `EHR_STATUS` commit (`text::status_ctes`).
    Status,
    /// The directory slot's requirements and the `ehr_folder` membership of
    /// a new FOLDER hierarchy (`text::folder_cte`).
    Folder,
    /// A party version, in the party domain (`text::party_ctes`), and with
    /// `door` the policy and definition revisions read through the clinical
    /// door (#6252).
    Party {
        /// Whether the revisions are read through the clinical door.
        door: bool,
        /// Whether the version leaves a note for the journal of withdrawals
        /// (`withdrawal_note::cte`).
        withdraws: bool,
    },
}

/// The promoted `ehr` columns of an `EHR_STATUS` commit, written by its
/// guarded statement, which then requires no modifiable EHR: the status is
/// what sets `is_modifiable` (RM ehr master04 §EHR Active Status).
#[derive(Clone)]
pub struct StatusSync {
    /// The subject's `external_ref` id.
    pub subject_id: Option<String>,
    /// The subject's `external_ref` namespace.
    pub subject_namespace: Option<String>,
    /// Whether the status states no subject, which leaves the EHR's as it
    /// stands, with its digest. An EHR the write creates has none.
    pub keeps_subject: bool,
    /// `EHR_STATUS.is_queryable`; `None` leaves the EHR's as it stands, and is
    /// `true` for an EHR the write creates.
    pub is_queryable: Option<bool>,
    /// `EHR_STATUS.is_modifiable`, as `is_queryable`.
    pub is_modifiable: Option<bool>,
    /// The digest of the subject reference the care projection matches.
    pub subject_digest: Option<Vec<u8>>,
}

impl std::fmt::Debug for StatusSync {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusSync")
            .field("is_queryable", &self.is_queryable)
            .field("is_modifiable", &self.is_modifiable)
            .finish_non_exhaustive()
    }
}

/// Which of a guarded commit's requirements held when it ran, and the
/// policy and definition revisions it read; written nothing unless all held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one requirement of the guarded statement, read off its result row"
)]
pub struct GuardFlags {
    /// The EHR still exists, is modifiable and is not restricted; for an EHR
    /// create, the statement inserted it.
    pub ehr: bool,
    /// The object's head is still the one the write was placed after.
    pub tip: bool,
    /// The object still carries no restriction mark of its own.
    pub mark: bool,
    /// The policy and definition revisions are still those judged on.
    pub policy: bool,
    /// The write's commit instant is not earlier than the head's.
    pub order: bool,
    /// No access fence of a party the decision read is above its revision.
    pub fence: bool,
    /// What a write judged on this replica's copies alone requires of the
    /// store held ([`Unread`]); `true` for a write a gate read judged.
    pub unread: bool,
    /// The policy revision the statement read.
    pub policy_now: Option<i64>,
    /// The definition revision the statement read.
    pub definitions_now: Option<i64>,
    /// No EHR held the created id at the statement's snapshot; `true` for
    /// any other write.
    pub id_free: bool,
    /// No EHR held the created subject at the statement's snapshot; `true`
    /// for any other write.
    pub subject_free: bool,
}

impl GuardFlags {
    /// Whether every requirement held.
    #[must_use]
    pub fn held(&self) -> bool {
        self.ehr && self.tip && self.mark && self.policy && self.order && self.fence && self.unread
    }

    /// The flags off the last row of a guarded statement.
    ///
    /// # Errors
    /// [`StorageError::Database`] when a column does not decode.
    pub(super) fn read(row: &sqlx::postgres::PgRow) -> Result<Self, StorageError> {
        use sqlx::Row as _;
        Ok(Self {
            ehr: row.try_get("ehr_held")?,
            tip: row.try_get("tip_held")?,
            mark: row.try_get("mark_held")?,
            policy: row.try_get("policy_held")?,
            order: row.try_get("order_held")?,
            fence: row.try_get("fence_held")?,
            unread: row.try_get("unread_held")?,
            policy_now: row.try_get("policy_now")?,
            definitions_now: row.try_get("definitions_now")?,
            id_free: true,
            subject_free: true,
        })
    }

    /// Nothing, when every requirement held.
    ///
    /// # Errors
    /// [`StorageError::GuardMoved`] naming the flags otherwise.
    pub(super) fn require(self) -> Result<(), StorageError> {
        if self.held() {
            Ok(())
        } else {
            Err(StorageError::GuardMoved(self))
        }
    }
}

/// `error` as [`StorageError::SubjectInUse`] when `uq_ehr_subject` refused
/// the subject `status` names (ITS-REST EHR API `409_EHR`).
pub(super) fn subject_in_use(error: sqlx::Error, status: &StatusSync) -> StorageError {
    match &error {
        sqlx::Error::Database(db) if db.constraint() == Some("uq_ehr_subject") => {
            StorageError::SubjectInUse(
                status.subject_id.clone().unwrap_or_else(|| "?".to_owned()),
                status
                    .subject_namespace
                    .clone()
                    .unwrap_or_else(|| "?".to_owned()),
            )
        }
        _ => StorageError::Database(error),
    }
}

/// The class of the advisory lock the writes of the `/directory` endpoint
/// take on their EHR, distinct from every other advisory lock class.
pub const DIRECTORY_SLOT_LOCK: i32 = 0x0D1E_C7A1;

/// One member of a guarded CONTRIBUTION statement ([`commit_set`]): a version
/// under its own audit, and the head its object must still have.
#[derive(Debug)]
pub struct SetMember<'a> {
    /// The version's own `commit_audit`.
    pub audit: super::commit::AuditRow<'a>,
    /// The version, its head upsert and its node rows.
    pub version: super::commit::FoldedVersion<'a>,
    /// The object's head ordinal the version was placed after (`None` for a
    /// create).
    pub expected_head: Option<i32>,
}

/// The CONTRIBUTION a guarded set statement writes ([`commit_set`]).
#[derive(Debug)]
pub struct SetHead<'a> {
    /// The CONTRIBUTION uid, server-minted or client-supplied.
    pub id: uuid::Uuid,
    /// The owning EHR.
    pub ehr_id: crate::ids::EhrId,
    /// The CONTRIBUTION's own audit.
    pub audit: super::commit::AuditRow<'a>,
    /// The one commit instant of the set, stamped on every audit and version.
    pub time_committed: jiff::Timestamp,
}

/// Write a CONTRIBUTION and every one of its `members` in one guarded
/// statement (`set_statement`).
///
/// Nothing is written unless the EHR is still modifiable and unrestricted,
/// every member's head and mark are unchanged, the revisions are those judged
/// on and no head is later than the set's instant. The members' blob
/// references and what an audit states beside its code and text
/// (`stated::keep`) follow in the caller's transaction.
///
/// # Errors
/// [`StorageError::GuardMoved`] when a requirement did not hold,
/// [`StorageError::ContributionUidInUse`] when the CONTRIBUTION uid is in
/// use, and [`StorageError::Database`] on a driver failure (a version key
/// refusing a member whose place a concurrent commit took among them).
pub async fn commit_set(
    conn: &mut sqlx::PgConnection,
    head: SetHead<'_>,
    members: &[SetMember<'_>],
    guard: &Guard,
) -> Result<jiff::Timestamp, StorageError> {
    use sqlx::Row as _;
    let known = head.audit.shares.of(false);
    let plan = SharedPlan::of(
        known,
        std::iter::once(&head.audit.shared).chain(members.iter().map(|m| &m.audit.shared)),
        FindOrStore::of(conn),
    );
    plan.store_new(conn).await?;
    let flags = (
        guard.fence.is_some(),
        guard.ehr.as_ref().map(|new| new.id),
        guard.intake_form(conn),
    );
    let query = guard
        .bind_leading(super::ehr_create::query((members, &plan), flags, || {
            text::set_statement(members, &plan, flags)
        }))
        .bind(head.id)
        .bind(head.ehr_id)
        .bind(guard.policy)
        .bind(guard.definitions)
        .bind(&guard.outbox)
        .bind(head.time_committed.to_string());
    let mut query =
        super::commit::bind_audit(query, &head.audit, plan.audit(0)).bind(guard.reservation);
    for (at, member) in members.iter().enumerate() {
        query = super::commit::bind_audit(query, &member.audit, plan.audit(at + 1));
        query = super::commit::bind_version(query, &member.version).bind(member.expected_head);
        query = crate::storage::node_write::bind_node_arrays(
            query,
            &member.version.rows.iter().collect::<Vec<_>>(),
        );
    }
    for member in members {
        query = super::commit::bind_episodes(query, &member.version);
    }
    let query = super::ehr_create::bind(query, guard.ehr.as_deref());
    let row = query
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| super::commit::uid_in_use(e.into(), head.id))?;
    if plan.inserts() {
        plan.remember(
            known,
            &row.try_get::<Vec<Option<i32>>, _>("shared_learned")?,
        );
    }
    super::ehr_create::read(&row, GuardFlags::read(&row)?, guard.ehr.is_some())?.require()?;
    if let Some(intake) = &guard.intake {
        intake.read(&row)?;
    }
    let audit = row.try_get("commit_audit_id")?;
    stated::keep(conn, audit, head.audit.change_type_text).await?;
    for member in members {
        let v = &member.version;
        crate::storage::blob_ref::record_uris(conn, v.vo_id, v.sys_version, v.blob_uris).await?;
        let of_audit = member.audit.change_type_text;
        if of_audit.is_some_and(|stated| stated.whole.is_some()) {
            let audit = stated::audit_of(conn, v.vo_id, v.sys_version).await?;
            stated::keep(conn, audit, of_audit).await?;
        }
    }
    Ok(row
        .try_get::<jiff_sqlx::Timestamp, _>("time_committed")?
        .to_jiff())
}
