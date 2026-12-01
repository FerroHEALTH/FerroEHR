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

use super::audit_shared::{SharedPlan, SharedRef, shared_value};
use crate::storage::error::StorageError;
use crate::storage::sql_text::{SqlText, Token};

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

/// What a guarded statement ([`statement`]) writes beside its version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Beside {
    /// Nothing.
    Nothing,
    /// The promoted `ehr` columns of an `EHR_STATUS` commit ([`status_ctes`]).
    Status,
    /// The directory slot's requirements and the `ehr_folder` membership of
    /// a new FOLDER hierarchy ([`folder_cte`]).
    Folder,
    /// A party version, in the party domain ([`party_ctes`]), and with
    /// `door` the policy and definition revisions read through the clinical
    /// door (#6252).
    Party {
        /// Whether the revisions are read through the clinical door.
        door: bool,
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
    /// `EHR_STATUS.is_queryable`.
    pub is_queryable: bool,
    /// `EHR_STATUS.is_modifiable`.
    pub is_modifiable: bool,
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
        self.ehr && self.tip && self.mark && self.policy && self.order && self.fence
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

/// What a guarded statement's leading CTEs read before its targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lead {
    /// The EHR row, read `FOR SHARE`, and the policy and definition revisions.
    Content,
    /// As [`Lead::Content`], and the directory slot as its gate read found it
    /// ([`DirectorySlot`]): the highest rank at `$first`, the slot's object
    /// at `$first + 1` and its head at `$first + 2`.
    Directory {
        /// The parameter of the highest rank.
        first: usize,
    },
    /// The EHR row, read `FOR UPDATE` by the `EHR_STATUS` commit that flips it,
    /// and the revisions.
    Status,
    /// The revisions and whether the created EHR's id and subject are free;
    /// the row ([`super::ehr_create::NewEhr`]) binds from `$first`.
    Create {
        /// The parameter of the system id.
        first: usize,
    },
    /// Nothing of an EHR, which the party domain does not hold; the commit
    /// side of the key-space fill gate when `$gate` holds
    /// (`party_binding::key_space`), and the policy and definition revisions
    /// through the clinical door when `door` holds (#6252).
    Party {
        /// The parameter that says whether the gate is taken.
        gate: usize,
        /// Whether the revisions are read through the clinical door.
        door: bool,
    },
}

impl Lead {
    /// What a create of EHR `ehr` at `time` adds to its gate, else nothing.
    fn creates(self, ehr: &str, time: &str) -> (String, &'static str, String) {
        match self {
            Self::Create { first } => super::ehr_create::requirements(ehr, first, time),
            _ => Default::default(),
        }
    }
}

/// The CTE `p` of a party statement's policy and definition revisions, read
/// through the clinical door (#6252).
const DOOR_REVISIONS: &str =
    ", p AS (SELECT cr.policy, cr.definitions FROM clinical_door.policy_revisions() cr)";

/// The leading CTEs of a guarded statement and its gate `g`: per `lead`, the
/// EHR row `ehr` read `FOR SHARE` (the lock a concurrent `EHR_STATUS` flip
/// waits on), or `FOR UPDATE` by the `status` commit that flips it, which
/// alone requires no modifiable EHR, or for a party the key-space gate;
/// each target's head row (`targets`, each object with the head it must
/// still have), the policy and definition revisions against `revisions`, and
/// every head no later than the commit instant `time`, and, when `fence`, the
/// access fences of [`super::fence::HELD`] (#6851). `g` holds a row only when
/// every requirement holds; `k` names each one's flag.
fn guard_ctes(
    ehr: &str,
    targets: &[(String, String)],
    time: &str,
    (revisions, lead, fence): ((&str, &str), Lead, bool),
) -> String {
    use std::fmt::Write as _;
    let (mut sql, writable, revised, gated) = match lead {
        Lead::Party { gate, door } => (
            format!(
                "WITH ks AS MATERIALIZED ( \
                     SELECT pg_advisory_xact_lock_shared({}::bigint) AS taken WHERE ${gate}::bool \
                 ){}",
                crate::party_binding::key_space::GATE,
                if door { DOOR_REVISIONS } else { "" }
            ),
            "true",
            door,
            " LEFT JOIN ks ON true",
        ),
        Lead::Create { .. } => (super::ehr_create::LEAD.to_owned(), "true", true, ""),
        Lead::Content | Lead::Directory { .. } | Lead::Status => {
            let (lock, writable) = if lead == Lead::Status {
                (
                    "UPDATE",
                    "COALESCE((SELECT NOT e.restricted FROM e), false)",
                )
            } else {
                (
                    "SHARE",
                    "COALESCE((SELECT e.modifiable AND NOT e.restricted FROM e), false)",
                )
            };
            (
                format!(
                    "WITH e AS ( \
                         SELECT COALESCE(x.is_modifiable, true) AS modifiable, \
                                x.restricted_at IS NOT NULL AS restricted \
                         FROM ehr x WHERE x.id = {ehr} FOR {lock} \
                     ), p AS (SELECT rr.policy, rr.definitions FROM request_revisions rr)"
                ),
                writable,
                true,
                "",
            )
        }
    };
    let mut tips = slot_held(ehr, lead);
    let (mut marks, mut orders) = (String::from("false"), String::from("true"));
    for (i, (vo, head)) in targets.iter().enumerate() {
        let _ = write!(
            sql,
            ", t{i} AS (SELECT h.head_sys_version, h.restricted_at IS NOT NULL AS restricted, \
             h.committed_at FROM vo_head h WHERE h.vo_id = {vo})"
        );
        let _ = write!(
            tips,
            " AND (SELECT t.head_sys_version FROM t{i} t) IS NOT DISTINCT FROM {head}::int"
        );
        let _ = write!(
            marks,
            " OR COALESCE((SELECT t.restricted FROM t{i} t), false)"
        );
        let _ = write!(
            orders,
            " AND COALESCE((SELECT t.committed_at <= {time}::timestamptz FROM t{i} t), true)"
        );
    }
    let (policy, definitions) = revisions;
    let (policy_held, policy_now, definitions_now) = if revised {
        (
            format!(
                "(SELECT p.policy FROM p) IS NOT DISTINCT FROM {policy}::bigint \
                 AND (SELECT p.definitions FROM p) IS NOT DISTINCT FROM {definitions}::bigint"
            ),
            "(SELECT p.policy FROM p)".to_owned(),
            "(SELECT p.definitions FROM p)".to_owned(),
        )
    } else {
        (
            "true".to_owned(),
            format!("{policy}::bigint"),
            format!("{definitions}::bigint"),
        )
    };
    let fence_held = if fence { super::fence::HELD } else { "true" };
    let (free, free_held, created) = lead.creates(ehr, time);
    let _ = write!(
        sql,
        ", k AS ( \
             SELECT {writable} AS ehr_held, \
                    ({tips}) AS tip_held, NOT ({marks}) AS mark_held, \
                    {policy_held} AS policy_held, \
                    ({orders}) AS order_held, \
                    {fence_held} AS fence_held, \
                    {policy_now} AS policy_now, \
                    {definitions_now} AS definitions_now{free} \
         ), g AS ( \
             SELECT 1 AS held FROM k{gated} \
             WHERE k.ehr_held AND k.tip_held AND k.mark_held AND k.policy_held AND k.order_held \
               AND k.fence_held{free_held} \
         ){created}"
    );
    sql
}

/// The class of the advisory lock the writes of the `/directory` endpoint
/// take on their EHR, distinct from every other advisory lock class.
pub const DIRECTORY_SLOT_LOCK: i32 = 0x0D1E_C7A1;

/// The directory slot requirement of a [`Lead::Directory`] statement in EHR
/// `ehr`, which joins its tip requirement: the highest rank and the slot's
/// head as its gate read found them ([`DirectorySlot`]), read by
/// `directory_slot_held` once its argument took the EHR's
/// [`DIRECTORY_SLOT_LOCK`]; `true` otherwise.
fn slot_held(ehr: &str, lead: Lead) -> String {
    match lead {
        // NOTE: RM ehr master04 §Folders allows many live hierarchies, so overlapping
        // directory writes serialise on a lock and read the slot afresh (#6354).
        Lead::Directory { first } => format!(
            "directory_slot_held( \
                 (SELECT true FROM (SELECT pg_advisory_xact_lock( \
                     {DIRECTORY_SLOT_LOCK}, hashtext({ehr}::text))) l), \
                 {ehr}::uuid, ${first}::int, ${}::uuid, ${}::int)",
            first + 1,
            first + 2
        ),
        Lead::Content | Lead::Status | Lead::Party { .. } | Lead::Create { .. } => {
            String::from("true")
        }
    }
}

/// The outbox CTE of a guarded statement: the event of CONTRIBUTION `id` in
/// EHR `ehr` with `envelope` at `time`, written once `from` wrote, under the
/// shared outbox lock and, when `marked` holds, unless the EHR carries a legal
/// mark, as [`super::commit::write_outbox`] writes it; the party domain holds
/// no `ehr` relation to read a mark from, and an EHR the statement creates none.
fn outbox_cte(
    id: &str,
    ehr: &str,
    (envelope, time): (&str, &str),
    from: &str,
    marked: bool,
) -> String {
    let unmarked = if marked {
        format!(
            " WHERE NOT EXISTS (SELECT 1 FROM ehr m WHERE m.id = {ehr} \
                 AND (m.restricted_at IS NOT NULL \
                      OR (m.research_objected_at IS NOT NULL \
                          AND m.research_objection_ground IS NULL)))"
        )
    } else {
        String::new()
    };
    format!(
        ", o AS ( \
             INSERT INTO event_outbox (contribution_id, ehr_id, envelope, committed_at) \
             SELECT {id}, {ehr}, {envelope}::jsonb, {time}::timestamptz \
             FROM (SELECT pg_advisory_xact_lock_shared( \
                       hashtext(current_schema() || '.event_outbox'), 0) \
                   FROM {from} WHERE {envelope}::jsonb IS NOT NULL) l{unmarked} \
         )"
    )
}

/// The reverse-relationship CTEs of a party version `vo` at `time`, from
/// `$targets`, as `party_reverse::replace` writes them, once `from` wrote: the
/// open rows of the targets the version no longer names are closed at `time`
/// (removed when they opened at it), and each named target without an open
/// row gets one. The two touch disjoint targets, so their order within the
/// statement does not matter; a `NULL` `$targets` writes nothing.
fn party_ctes(vo: &str, time: &str, targets: usize, from: &str) -> String {
    format!(
        ", rc AS ( \
             UPDATE party_relationship_target t SET valid_to = {time}::timestamptz FROM {from} \
             WHERE t.source_vo_id = {vo} AND t.valid_to IS NULL \
               AND t.valid_from < {time}::timestamptz \
               AND t.target_party_id <> ALL(${targets}::uuid[]) \
         ), re AS ( \
             DELETE FROM party_relationship_target t USING {from} \
             WHERE t.source_vo_id = {vo} AND t.valid_to IS NULL \
               AND t.valid_from >= {time}::timestamptz \
               AND t.target_party_id <> ALL(${targets}::uuid[]) \
         ), ri AS ( \
             INSERT INTO party_relationship_target (target_party_id, source_vo_id, valid_from) \
             SELECT DISTINCT x.target, {vo}, {time}::timestamptz \
             FROM {from}, unnest(${targets}::uuid[]) AS x(target) \
             ON CONFLICT (target_party_id, source_vo_id) WHERE valid_to IS NULL DO NOTHING \
         )"
    )
}

/// The reservation CTE of a guarded statement: `reservation`, the audit
/// records' reservation, inserted once the CONTRIBUTION is, when one is held.
fn reservation_cte(reservation: &str) -> String {
    format!(
        ", r AS ( \
             INSERT INTO audit_reservation (id) \
             SELECT {reservation} FROM c WHERE {reservation}::uuid IS NOT NULL \
         )"
    )
}

/// The last row of a guarded statement: each requirement's flag, the
/// revisions it read, the audit `audit` and CONTRIBUTION `c` it wrote, and
/// `extra` columns.
fn flags_row(audit: &str, extra: &str) -> String {
    format!(
        " SELECT k.ehr_held, k.tip_held, k.mark_held, k.policy_held, k.order_held, \
                k.fence_held, k.policy_now, k.definitions_now, \
                {audit}.id AS commit_audit_id, {audit}.time_committed, c.id AS contribution_id{extra} \
         FROM k LEFT JOIN {audit} ON true LEFT JOIN c ON true"
    )
}

/// The `ehr` column CTEs of an `EHR_STATUS` commit in EHR `ehr`, from `$first`
/// (the five columns, then the notification channel), written once the
/// CONTRIBUTION is, as `ehr_repo::update_promoted_columns` writes them; a
/// moved subject, its namespace or its id, notifies every replica's access
/// copy (#5513, #6238).
fn status_ctes(ehr: &str, first: usize) -> String {
    format!(
        ", es AS ( \
             UPDATE ehr SET subject_id = ${}, subject_namespace = ${}, is_queryable = ${}, \
                            is_modifiable = ${}, subject_digest = ${} \
             FROM c WHERE ehr.id = {ehr} \
             RETURNING (OLD.subject_namespace, OLD.subject_id) \
                       IS DISTINCT FROM (NEW.subject_namespace, NEW.subject_id) AS moved \
         ), en AS (SELECT pg_notify(${}, {ehr}::text) FROM es WHERE es.moved)",
        first,
        first + 1,
        first + 2,
        first + 3,
        first + 4,
        first + 5
    )
}

/// The `ehr_folder` row of a new FOLDER hierarchy `vo` in EHR `ehr`, written
/// once its version is when `$first + 3` holds, at the rank after `$first`,
/// the highest its gate read found: a hierarchy committed since took that
/// rank, so `pk_ehr_folder` refuses this one and the write is judged again
/// (#6318).
fn folder_cte(ehr: &str, vo: &str, first: usize) -> String {
    format!(
        ", fm AS ( \
             INSERT INTO ehr_folder (ehr_id, rank, vo_id) \
             SELECT {ehr}, ${first}::int + 1, {vo} FROM v WHERE ${}::bool \
         )",
        first + 3
    )
}

/// The audit insert of a guarded statement, `name`, of the audit at `first`
/// (five parameters, the first naming its shared part as `shared` says) at
/// `time`, written once `from` holds a row.
fn audit_cte(name: &str, first: usize, time: &str, from: &str, shared: SharedRef) -> String {
    format!(
        "{name} AS ( \
             INSERT INTO commit_audit_facts (shared, change_type, description, committer, \
                                             attestation, time_committed) \
             SELECT {}, ${}, ${}::jsonb, ${}::jsonb, ${}, {time}::timestamptz FROM {from} \
             RETURNING id, time_committed \
         )",
        rendered(|sql| shared_value(sql, shared, first)),
        first + 1,
        first + 2,
        first + 3,
        first + 4
    )
}

/// The text `write` writes to an empty [`SqlText`].
fn rendered(write: impl FnOnce(&mut SqlText)) -> String {
    let mut sql = SqlText::new();
    write(&mut sql);
    sql.finish()
}

/// The statement text of [`super::commit::Folded::Guarded`].
///
/// The parameters of [`super::commit::Folded::Standalone`] up to `$27`, then
/// `$28` the expected head ordinal, `$29` the policy revision, `$30` the
/// definition revision, `$31` the outbox envelope, `$32` the audit
/// reservation and the node arrays from `$33`; then the columns of
/// [`status_ctes`], a [`DirectorySlot`], or the key-space flag and reverse
/// targets of [`party_ctes`]; then the episodes `placement` writes; and last,
/// when `fence`, the digests and revision of [`super::fence::HELD`].
/// Every insert reads from the one before it, so nothing is written unless
/// every requirement holds; the last row names a flag per requirement.
pub(super) fn statement(
    beside: Beside,
    placement: super::head_upsert::Placement,
    plan: &SharedPlan,
    fence: bool,
) -> String {
    let after_nodes = 33 + crate::storage::node_write::node_array_count();
    let beside_params = match beside {
        Beside::Status => 6,
        Beside::Folder => 4,
        Beside::Party { .. } => 2,
        Beside::Nothing => 0,
    };
    let episodes = after_nodes + beside_params;
    let (sync, notified) = match beside {
        Beside::Status => (
            status_ctes("$7", after_nodes),
            ", (SELECT count(*) FROM en) AS notified",
        ),
        Beside::Folder => (folder_cte("$7", "$8", after_nodes), ""),
        Beside::Party { .. } => (party_ctes("$8", "$22", after_nodes + 1, "v"), ""),
        Beside::Nothing => (String::new(), ""),
    };
    let lead = match beside {
        Beside::Status => Lead::Status,
        Beside::Party { door } => Lead::Party {
            gate: after_nodes,
            door,
        },
        Beside::Folder => Lead::Directory { first: after_nodes },
        Beside::Nothing => Lead::Content,
    };
    let text = format!(
        "{}{}, {}, c AS ( \
             INSERT INTO contribution (id, ehr_id, commit_audit_id) \
             SELECT $6, $7, a.id FROM a RETURNING id \
         ){}{}{}{}{}",
        guard_ctes(
            "$7",
            &[("$8".to_owned(), "$28".to_owned())],
            "$22",
            (("$29", "$30"), lead, fence)
        ),
        rendered(|sql| {
            plan.ctes(sql, &[1], ", ");
        }),
        audit_cte("a", 1, "$22", "g", plan.audit(0)),
        rendered(|sql| super::commit::version_ctes(
            sql,
            None,
            [
                Token::Param(7),
                Token::Text("c.id"),
                Token::Text("a.id"),
                Token::Text("a, c"),
            ],
            8,
            (33, placement, episodes, false),
        )),
        sync,
        outbox_cte(
            "$6",
            "$7",
            ("$31", "$22"),
            "v",
            !matches!(beside, Beside::Party { .. })
        ),
        reservation_cte("$32"),
        flags_row(
            "a",
            &format!("{notified}{}", rendered(|sql| plan.learned_column(sql)))
        )
    );
    if fence {
        super::fence::leading(&text)
    } else {
        text
    }
}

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

/// The parameters one member binds beside its node arrays: five of its audit,
/// twenty of its version and its expected head.
const MEMBER_SCALARS: usize = 26;

/// The statement text of a guarded CONTRIBUTION of `n` members.
///
/// `$1` the CONTRIBUTION uid, `$2` the EHR, `$3` the policy revision, `$4`
/// the definition revision, `$5` the outbox envelope, `$6` the commit instant
/// `$7` to `$11` the CONTRIBUTION's audit and `$12` the audit reservation;
/// then each member's audit,
/// version, expected head and node arrays in turn. Each member repeats the
/// single write's audit, version, head-upsert and node CTEs under its own
/// names. The members whose placement writes their episodes bind them next,
/// in member order, and last, when `create`, the row of
/// [`super::ehr_create::NewEhr`], which every write reads from; when `fence`,
/// the fence markers of [`super::fence::HELD`] lead ([`super::fence::leading`]).
fn set_statement(
    members: &[SetMember<'_>],
    plan: &SharedPlan,
    (fence, create): (bool, bool),
) -> String {
    use std::fmt::Write as _;
    let n = members.len();
    let stride = MEMBER_SCALARS + crate::storage::node_write::node_array_count();
    let base = |i: usize| 13 + i * stride;
    let mut next_episodes = base(n);
    let (lead, from) = match create.then(|| super::ehr_create::first(members, base(n))) {
        Some(first) => (Lead::Create { first }, "ne"),
        None => (Lead::Content, "g"),
    };
    let targets: Vec<(String, String)> = (0..n)
        .filter(|_| !create)
        .map(|i| (format!("${}", base(i) + 5), format!("${}", base(i) + 25)))
        .collect();
    let firsts: Vec<usize> = std::iter::once(7).chain((0..n).map(base)).collect();
    let mut sql = format!(
        "{}{}, {}, c AS ( \
             INSERT INTO contribution (id, ehr_id, commit_audit_id) \
             SELECT $1, $2, ca.id FROM ca RETURNING id \
         )",
        guard_ctes("$2", &targets, "$6", (("$3", "$4"), lead, fence)),
        rendered(|sql| {
            plan.ctes(sql, &firsts, ", ");
        }),
        audit_cte("ca", 7, "$6", from, plan.audit(0)),
    );
    for (i, member) in members.iter().enumerate() {
        let b = base(i);
        let placement = super::head_upsert::Placement::of(&member.version);
        let episodes = next_episodes;
        if placement == super::head_upsert::Placement::Placed {
            next_episodes += 1;
        }
        let _ = write!(
            sql,
            ", {}{}",
            audit_cte(&format!("a{i}"), b, "$6", "c", plan.audit(i + 1)),
            rendered(|sql| super::commit::version_ctes(
                sql,
                Some(i),
                [
                    Token::Param(2),
                    Token::Text("c.id"),
                    Token::Named("a", Some(i), ".id"),
                    Token::Named("a", Some(i), ", c"),
                ],
                b + 5,
                (b + MEMBER_SCALARS, placement, episodes, create),
            ))
        );
    }
    let _ = write!(
        sql,
        "{}{}{}",
        outbox_cte("$1", "$2", ("$5", "$6"), "c", !create),
        reservation_cte("$12"),
        flags_row(
            "ca",
            &super::ehr_create::row(rendered(|sql| plan.learned_column(sql)), create)
        )
    );
    if fence {
        super::fence::leading(&sql)
    } else {
        sql
    }
}

/// Write a CONTRIBUTION and every one of its `members` in one guarded
/// statement (`set_statement`).
///
/// Nothing is written unless the EHR is still modifiable and unrestricted,
/// every member's head and mark are unchanged, the revisions are those judged
/// on and no head is later than the set's instant. The members' blob
/// references follow in the caller's transaction.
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
    );
    let flags = (guard.fence.is_some(), guard.ehr.is_some());
    let query = super::fence::bind(
        super::ehr_create::query((members, &plan), flags, || {
            set_statement(members, &plan, flags)
        }),
        guard.fence.as_deref(),
    )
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
    for member in members {
        let v = &member.version;
        crate::storage::blob_ref::record_uris(conn, v.vo_id, v.sys_version, v.blob_uris).await?;
    }
    Ok(row
        .try_get::<jiff_sqlx::Timestamp, _>("time_committed")?
        .to_jiff())
}
