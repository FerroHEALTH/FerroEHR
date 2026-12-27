// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statement texts of a guarded commit ([`super::commit_set`],
//! [`commit::Folded::Guarded`]). No openEHR spec
//! governs the SQL: our own design.

use super::{Beside, DIRECTORY_SLOT_LOCK, SetMember};
use crate::db::server_version::FindOrStore;
use crate::storage::ehr_repo::ONE_OF_A_KIND_LOCK;
use crate::storage::sql_text::{SqlText, Token};
use crate::storage::version_repo::audit_shared::{SharedPlan, SharedRef, shared_value};
use crate::storage::version_repo::{commit, ehr_create, fence, head_upsert};

/// What a guarded statement's leading CTEs read before its targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lead {
    /// The EHR row, read `FOR SHARE`, and the policy and definition revisions.
    Content,
    /// As [`Lead::Content`], and the directory slot as its gate read found it
    /// ([`super::DirectorySlot`]): the highest rank at `$first`, the slot's object
    /// at `$first + 1`, its head at `$first + 2` and whether the write adds a
    /// hierarchy at `$first + 3`.
    Directory {
        /// The parameter of the highest rank.
        first: usize,
    },
    /// The EHR row, read `FOR UPDATE` by the `EHR_STATUS` commit that flips it,
    /// and the revisions.
    Status,
    /// The revisions and whether the created EHR's id and subject are free;
    /// the row ([`ehr_create::NewEhr`]) binds from `$first`.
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

/// The CTE `p` of a party statement's policy and definition revisions, read
/// through the clinical door (#6252).
const DOOR_REVISIONS: &str =
    ", p AS (SELECT cr.policy, cr.definitions FROM clinical_door.policy_revisions() cr)";

/// Writes to `sql` the leading CTEs of a guarded statement in EHR `ehr`
/// per `lead`, and returns its EHR requirement, whether it reads the
/// revisions from `p`, and the join the gate `g` takes.
fn lead_ctes(sql: &mut SqlText, ehr: Token, lead: Lead) -> (&'static str, bool, &'static str) {
    match lead {
        Lead::Party { gate, door } => {
            sql.push("WITH ks AS MATERIALIZED ( SELECT pg_advisory_xact_lock_shared(")
                .integer(crate::party_binding::key_space::GATE)
                .push("::bigint) AS taken WHERE ")
                .param(gate)
                .push("::bool )");
            if door {
                sql.push(DOOR_REVISIONS);
            }
            ("true", door, " LEFT JOIN ks ON true")
        }
        Lead::Create { .. } => {
            sql.push(ehr_create::LEAD);
            ("true", true, "")
        }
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
            sql.push(
                "WITH e AS ( SELECT COALESCE(x.is_modifiable, true) AS modifiable, \
                 x.restricted_at IS NOT NULL AS restricted FROM ehr x WHERE x.id = ",
            )
            .token(ehr)
            .push(" FOR ")
            .push(lock)
            .push(" ), p AS (SELECT rr.policy, rr.definitions FROM request_revisions rr)");
            (writable, true, "")
        }
    }
}

/// What a guarded statement checks beside the requirements every one reads.
#[derive(Debug, Clone, Copy)]
struct Checks {
    /// The access fences (#6851).
    fence: bool,
    /// For a write judged on this replica's copies alone, the first of its
    /// [`UNREAD_PARAMS`] placeholders (#7658).
    unread: Option<usize>,
}

/// The placeholders the requirements of a write judged on this replica's
/// copies alone read ([`unread_held`]), bound after the fence check's and the
/// intake's (#7658).
pub(in crate::storage::version_repo) const UNREAD_PARAMS: usize = 8;

/// Writes to `sql` what a write judged on this replica's copies alone, with
/// no gate read, requires of the store in EHR `ehr` (#7658), from the
/// leading placeholder `$first`: the settings revision its verdict was judged
/// on, unless `NULL`, is the one `access_revision_of` reads, and, when
/// `$first + 5` holds, the party store's revisions the door reads against the
/// facts snapshot `$first + 1` prove the copies its decision rested on held:
/// the newest grant stamp below `$first + 2` and the newest binding stamp
/// below `$first + 4`, each unless `NULL`, and no caller facts stamp unseen
/// when `$first + 3` holds, as `party_binding::request::write_held` judges a
/// gate read's. Its access fences are [`fence_at_own`]'s.
fn unread_held(sql: &mut SqlText, ehr: Token, first: usize) {
    sql.push("COALESCE((")
        .leading(first)
        .push(
            "::jsonb IS NULL OR COALESCE((SELECT ar.revision FROM access_revision_of ar \
             WHERE ar.ehr_id = ",
        )
        .token(ehr)
        .push(")::jsonb, '[null, null, null]'::jsonb) = ")
        .leading(first)
        .push("::jsonb) AND (NOT ")
        .leading(first + 5)
        .push("::bool OR (SELECT (pr.grants < ")
        .leading(first + 2)
        .push("::bigint OR ")
        .leading(first + 2)
        .push("::bigint IS NULL) AND NOT (pr.facts_behind AND ")
        .leading(first + 3)
        .push("::bool) AND (pr.bindings < ")
        .leading(first + 4)
        .push("::bigint OR ")
        .leading(first + 4)
        .push("::bigint IS NULL) FROM party_door.party_revisions(")
        .leading(first + 1)
        .push("::pg_snapshot) pr)), false)");
}

/// Writes to `sql` whether the access fences of the digests at the leading
/// placeholder `$first + 6`, unless `NULL`, hold in the epoch `$first + 7`
/// at the statement's own snapshot, as `fence::held` reads them at a gate
/// read's, for a write whose statement proves its copies held at that
/// snapshot ([`unread_held`], #7658).
fn fence_at_own(sql: &mut SqlText, first: usize) {
    sql.push("(")
        .leading(first + 6)
        .push("::bytea[] IS NULL OR NOT EXISTS (SELECT 1 FROM access_fence f WHERE f.key = ANY(")
        .leading(first + 6)
        .push(
            "::bytea[] || '\\x00000000000000000000000000000000'::bytea) \
             AND CASE WHEN f.epoch = ",
        )
        .leading(first + 7)
        .push(
            "::bigint THEN NOT pg_visible_in_snapshot(f.xact, pg_current_snapshot()) \
             ELSE f.key = '\\x00000000000000000000000000000000'::bytea END))",
        );
}

/// The leading CTEs of a guarded statement and its gate `g`: per `lead`, the
/// EHR row `ehr` read `FOR SHARE` (the lock a concurrent `EHR_STATUS` flip
/// waits on), or `FOR UPDATE` by the `status` commit that flips it, which
/// alone requires no modifiable EHR, or for a party the key-space gate;
/// each target's head row (`targets`, each object with the head it must
/// still have), the policy and definition revisions against `revisions`, and
/// every head no later than the commit instant `time`, and, when `fence`, the
/// access fences of [`fence::held`] (#6851). `g` holds a row only when
/// every requirement holds; `k` names each one's flag.
fn guard_ctes(
    sql: &mut SqlText,
    ehr: Token,
    targets: &[(Token, Token)],
    time: Token,
    ((policy, definitions), lead, checks): ((Token, Token), Lead, Checks),
) {
    let Checks { fence, unread } = checks;
    let (writable, revised, gated) = lead_ctes(sql, ehr, lead);
    for (i, (vo, _)) in targets.iter().enumerate() {
        sql.push(", t")
            .index(i)
            .push(
                " AS (SELECT h.head_sys_version, h.restricted_at IS NOT NULL AS restricted, \
                 h.committed_at FROM vo_head h WHERE h.vo_id = ",
            )
            .token(*vo)
            .push(")");
    }
    sql.push(", k AS ( SELECT ")
        .push(writable)
        .push(" AS ehr_held, (");
    slot_held(sql, ehr, lead);
    for (i, (_, head)) in targets.iter().enumerate() {
        sql.push(" AND (SELECT t.head_sys_version FROM t")
            .index(i)
            .push(" t) IS NOT DISTINCT FROM ")
            .token(*head)
            .push("::int");
    }
    sql.push(") AS tip_held, NOT (false");
    for i in 0..targets.len() {
        sql.push(" OR COALESCE((SELECT t.restricted FROM t")
            .index(i)
            .push(" t), false)");
    }
    sql.push(") AS mark_held, ");
    if revised {
        sql.push("(SELECT p.policy FROM p) IS NOT DISTINCT FROM ")
            .token(policy)
            .push("::bigint AND (SELECT p.definitions FROM p) IS NOT DISTINCT FROM ")
            .token(definitions)
            .push("::bigint");
    } else {
        sql.push("true");
    }
    sql.push(" AS policy_held, (true");
    for i in 0..targets.len() {
        sql.push(" AND COALESCE((SELECT t.committed_at <= ")
            .token(time)
            .push("::timestamptz FROM t")
            .index(i)
            .push(" t), true)");
    }
    sql.push(") AS order_held, ");
    match (fence, unread) {
        (true, _) => fence::held(sql),
        (false, Some(first)) => fence_at_own(sql, first),
        (false, None) => {
            sql.push("true");
        }
    }
    sql.push(" AS fence_held, ");
    match unread {
        Some(first) => unread_held(sql, ehr, first),
        None => {
            sql.push("true");
        }
    }
    sql.push(" AS unread_held, ");
    if revised {
        sql.push("(SELECT p.policy FROM p) AS policy_now, (SELECT p.definitions FROM p)");
    } else {
        sql.token(policy)
            .push("::bigint AS policy_now, ")
            .token(definitions)
            .push("::bigint");
    }
    sql.push(" AS definitions_now");
    if let Lead::Create { first } = lead {
        ehr_create::free(sql, ehr, first);
    }
    sql.push(" ), g AS ( SELECT 1 AS held FROM k")
        .push(gated)
        .push(
            " WHERE k.ehr_held AND k.tip_held AND k.mark_held AND k.policy_held AND k.order_held \
             AND k.fence_held AND k.unread_held",
        );
    if let Lead::Create { first } = lead {
        sql.push(ehr_create::FREE_HELD).push(" )");
        ehr_create::insert(sql, ehr, first, time);
    } else {
        sql.push(" )");
    }
}
/// The directory slot requirement of a [`Lead::Directory`] statement in EHR
/// `ehr`, which joins its tip requirement: the highest rank and the slot's
/// head as its gate read found them ([`super::DirectorySlot`]), read by
/// `directory_slot_held` once its argument took the EHR's
/// [`super::DIRECTORY_SLOT_LOCK`]; `true` otherwise. A new hierarchy
/// (`$first + 3`) takes [`ONE_OF_A_KIND_LOCK`] before it, so a CONTRIBUTION that
/// adds one or brings one back waits for it, or is seen by it.
fn slot_held(sql: &mut SqlText, ehr: Token, lead: Lead) {
    match lead {
        // NOTE: RM ehr master04 §Folders allows many live hierarchies, so overlapping
        // directory writes serialise on a lock and read the slot afresh (#6354).
        Lead::Directory { first } => {
            // NOTE: our own design (#8498), the EHR row is read before either lock, the order
            // every writer keeps, and the sort hands the aggregate the locks in their order.
            sql.push("directory_slot_held( (SELECT count(pg_advisory_xact_lock(l.class, hashtext(")
                .token(ehr)
                .push("::text))) > 0 FROM (SELECT w.class FROM (SELECT count(*) FROM e) AS r, (VALUES (1, ")
                .integer(i64::from(ONE_OF_A_KIND_LOCK))
                .push(", ")
                .param(first + 3)
                .push("::bool), (2, ")
                .integer(i64::from(DIRECTORY_SLOT_LOCK))
                .push(", true)) AS w (ord, class, wanted) WHERE w.wanted ORDER BY w.ord) AS l), ")
                .token(ehr)
                .push("::uuid, ")
                .param(first)
                .push("::int, ")
                .param(first + 1)
                .push("::uuid, ")
                .param(first + 2)
                .push("::int)");
        }
        Lead::Content | Lead::Status | Lead::Party { .. } | Lead::Create { .. } => {
            sql.push("true");
        }
    }
}
/// The outbox CTE of a guarded statement: the event of CONTRIBUTION `id` in
/// EHR `ehr` with `envelope` at `time`, written once `from` wrote, under the
/// shared outbox lock, as [`commit::write_outbox`] writes it.
fn outbox_cte(
    sql: &mut SqlText,
    id: Token,
    ehr: Token,
    (envelope, time): (Token, Token),
    from: Token,
) {
    sql.push(
        ", o AS ( INSERT INTO event_outbox (contribution_id, ehr_id, envelope, committed_at) \
         SELECT ",
    )
    .token(id)
    .push(", ")
    .token(ehr)
    .push(", ")
    .token(envelope)
    .push("::jsonb, ")
    .token(time)
    .push(
        "::timestamptz FROM (SELECT pg_advisory_xact_lock_shared( \
         hashtext(current_schema() || '.event_outbox'), 0) FROM ",
    )
    .token(from)
    .push(" WHERE ")
    .token(envelope)
    .push("::jsonb IS NOT NULL) l )");
}
/// The reverse-relationship CTEs of a party version `vo` at `time`, from
/// `$targets`, as `party_reverse::replace` writes them, once `from` wrote: the
/// open rows of the targets the version no longer names are closed at `time`
/// (removed when they opened at it), and each named target without an open
/// row gets one. The two touch disjoint targets, so their order within the
/// statement does not matter; a `NULL` `$targets` writes nothing.
fn party_ctes(sql: &mut SqlText, vo: Token, time: Token, targets: usize, from: Token) {
    sql.push(", rc AS ( UPDATE party_relationship_target t SET valid_to = ")
        .token(time)
        .push("::timestamptz FROM ")
        .token(from)
        .push(" WHERE t.source_vo_id = ")
        .token(vo)
        .push(" AND t.valid_to IS NULL AND t.valid_from < ")
        .token(time)
        .push("::timestamptz AND t.target_party_id <> ALL(")
        .param(targets)
        .push("::uuid[]) ), re AS ( DELETE FROM party_relationship_target t USING ")
        .token(from)
        .push(" WHERE t.source_vo_id = ")
        .token(vo)
        .push(" AND t.valid_to IS NULL AND t.valid_from >= ")
        .token(time)
        .push("::timestamptz AND t.target_party_id <> ALL(")
        .param(targets)
        .push(
            "::uuid[]) ), ri AS ( \
             INSERT INTO party_relationship_target (target_party_id, source_vo_id, valid_from) \
             SELECT DISTINCT x.target, ",
        )
        .token(vo)
        .push(", ")
        .token(time)
        .push("::timestamptz FROM ")
        .token(from)
        .push(", unnest(")
        .param(targets)
        .push(
            "::uuid[]) AS x(target) \
             ON CONFLICT (target_party_id, source_vo_id) WHERE valid_to IS NULL DO NOTHING )",
        );
}
/// The reservation CTE of a guarded statement: `reservation`, the audit
/// records' reservation, inserted once the CONTRIBUTION is, when one is held.
fn reservation_cte(sql: &mut SqlText, reservation: Token) {
    sql.push(", r AS ( INSERT INTO audit_reservation (id) SELECT ")
        .token(reservation)
        .push(" FROM c WHERE ")
        .token(reservation)
        .push("::uuid IS NOT NULL )");
}
/// The text of a guarded statement, its leading placeholders those of the
/// fence check when `fence` ([`fence::PARAMS`]), then, when `intake` names
/// the server's form, those of the intake it carries
/// ([`crate::access_log::intake::beside::BesideIntake::PARAMS`]), and last,
/// when `unread`, those of [`unread_held`], with what the statement checks.
fn opened(fence: bool, intake: Option<FindOrStore>, unread: bool) -> (SqlText, Checks) {
    let fenced = if fence { fence::PARAMS } else { 0 };
    let carried = if intake.is_some() {
        crate::access_log::intake::beside::BesideIntake::PARAMS
    } else {
        0
    };
    let unread_params = if unread { UNREAD_PARAMS } else { 0 };
    let checks = Checks {
        fence,
        unread: unread.then_some(fenced + carried + 1),
    };
    (SqlText::after(fenced + carried + unread_params), checks)
}

/// The intake CTEs of the access-log entries a guarded statement writes
/// beside its CONTRIBUTION `c` when `intake` names the server's form, in place
/// of a reservation (#7557), their placeholders leading after the fence
/// check's.
fn intake_ctes(sql: &mut SqlText, fence: bool, intake: Option<FindOrStore>) {
    if let Some(form) = intake {
        sql.push(", ");
        let first = if fence { fence::PARAMS + 1 } else { 1 };
        crate::access_log::intake::beside::beside_ctes(sql, first, form);
    }
}

/// The last row of a guarded statement: each requirement's flag, the
/// revisions it read, the audit `audit` and CONTRIBUTION `c` it wrote, the
/// `notified` column, the parts `plan` learned, when `intake` the token ids
/// its intake resolved and, when `create`, what [`ehr_create::read`] reads.
fn flags_row(
    sql: &mut SqlText,
    audit: &'static str,
    (notified, create, intake): (&'static str, bool, bool),
    plan: &SharedPlan,
) {
    sql.push(
        " SELECT k.ehr_held, k.tip_held, k.mark_held, k.policy_held, k.order_held, \
         k.fence_held, k.unread_held, k.policy_now, k.definitions_now, ",
    )
    .push(audit)
    .push(".id AS commit_audit_id, ")
    .push(audit)
    .push(".time_committed, c.id AS contribution_id")
    .push(notified);
    plan.learned_column(sql);
    if intake {
        sql.push(crate::access_log::intake::beside::INTAKE_RESOLVED);
    }
    ehr_create::row(sql, create);
    sql.push(" FROM k LEFT JOIN ")
        .push(audit)
        .push(" ON true LEFT JOIN c ON true");
}
/// The `ehr` column CTEs of an `EHR_STATUS` commit in EHR `ehr`, from `$first`
/// (the five columns, then the notification channel), written once the
/// CONTRIBUTION is, as `ehr_repo::update_promoted_columns` writes them; a
/// moved subject, its namespace or its id, notifies every replica's access
/// copy (#5513, #6238).
fn status_ctes(sql: &mut SqlText, ehr: Token, first: usize) {
    sql.push(", es AS ( UPDATE ehr SET subject_id = ")
        .param(first)
        .push(", subject_namespace = ")
        .param(first + 1)
        .push(", is_queryable = COALESCE(")
        .param(first + 2)
        .push(", ehr.is_queryable), is_modifiable = COALESCE(")
        .param(first + 3)
        .push(", ehr.is_modifiable), subject_digest = ")
        .param(first + 4)
        .push(" FROM c WHERE ehr.id = ")
        .token(ehr)
        .push(
            " RETURNING (OLD.subject_namespace, OLD.subject_id) \
             IS DISTINCT FROM (NEW.subject_namespace, NEW.subject_id) AS moved \
             ), en AS (SELECT pg_notify(",
        )
        .param(first + 5)
        .push(", ")
        .token(ehr)
        .push("::text) FROM es WHERE es.moved)");
}
/// The `ehr_folder` row of a new FOLDER hierarchy `vo` in EHR `ehr`, written
/// once its version is when `$first + 3` holds, at the rank after `$first`,
/// the highest its gate read found: a hierarchy committed since took that
/// rank, so `pk_ehr_folder` refuses this one and the write is judged again
/// (#6318).
fn folder_cte(sql: &mut SqlText, ehr: Token, vo: Token, first: usize) {
    sql.push(", fm AS ( INSERT INTO ehr_folder (ehr_id, rank, vo_id) SELECT ")
        .token(ehr)
        .push(", ")
        .param(first)
        .push("::int + 1, ")
        .token(vo)
        .push(" FROM v WHERE ")
        .param(first + 3)
        .push("::bool )");
}
/// The audit insert of a guarded statement, `name`, of the audit at `first`
/// (five parameters, the first naming its shared part as `shared` says) at
/// `time`, written once `from` holds a row.
fn audit_cte(
    sql: &mut SqlText,
    name: Token,
    first: usize,
    (time, from): (Token, Token),
    shared: SharedRef,
) {
    sql.token(name).push(
        " AS ( INSERT INTO commit_audit_facts (shared, change_type, description, committer, \
         attestation, time_committed) SELECT ",
    );
    shared_value(sql, shared, first);
    sql.push(", ")
        .param(first + 1)
        .push(", ")
        .param(first + 2)
        .push("::jsonb, ")
        .param(first + 3)
        .push("::jsonb, ")
        .param(first + 4)
        .push(", ")
        .token(time)
        .push("::timestamptz FROM ")
        .token(from)
        .push(" RETURNING id, time_committed )");
}
/// The statement text of [`commit::Folded::Guarded`].
///
/// The parameters of [`commit::Folded::Standalone`] up to `$27`, then
/// `$28` the expected head ordinal, `$29` the policy revision, `$30` the
/// definition revision, `$31` the outbox envelope, `$32` the audit
/// reservation and the node arrays from `$33`; then the columns of
/// [`status_ctes`], a [`super::DirectorySlot`], or the key-space flag and reverse
/// targets of [`party_ctes`]; then the episodes `placement` writes; the
/// fence check's, the intake's and an unread write's placeholders lead
/// ([`opened`]). Every insert reads from the one before it, so nothing is written unless
/// every requirement holds; the last row names a flag per requirement.
pub(in crate::storage::version_repo) fn statement(
    beside: Beside,
    placement: head_upsert::Placement,
    plan: &SharedPlan,
    (fence, intake, unread): (bool, Option<FindOrStore>, bool),
) -> String {
    let after_nodes = 33 + crate::storage::node_write::node_array_count();
    let beside_params = match beside {
        Beside::Status => 6,
        Beside::Folder => 4,
        Beside::Party { .. } => 2,
        Beside::Nothing => 0,
    };
    let episodes = after_nodes + beside_params;
    let lead = match beside {
        Beside::Status => Lead::Status,
        Beside::Party { door } => Lead::Party {
            gate: after_nodes,
            door,
        },
        Beside::Folder => Lead::Directory { first: after_nodes },
        Beside::Nothing => Lead::Content,
    };
    let (mut sql, checks) = opened(fence, intake, unread);
    guard_ctes(
        &mut sql,
        Token::Param(7),
        &[(Token::Param(8), Token::Param(28))],
        Token::Param(22),
        ((Token::Param(29), Token::Param(30)), lead, checks),
    );
    plan.ctes(&mut sql, &[1], ", ");
    sql.push(", ");
    audit_cte(
        &mut sql,
        Token::Text("a"),
        1,
        (Token::Param(22), Token::Text("g")),
        plan.audit(0),
    );
    sql.push(
        ", c AS ( INSERT INTO contribution (id, ehr_id, commit_audit_id) \
         SELECT ",
    )
    .param(6)
    .push(", ")
    .param(7)
    .push(", a.id FROM a RETURNING id )");
    commit::text::version_ctes(
        &mut sql,
        None,
        [
            Token::Param(7),
            Token::Text("c.id"),
            Token::Text("a.id"),
            Token::Text("a, c"),
        ],
        8,
        (33, placement, episodes, false),
    );
    let notified = match beside {
        Beside::Status => {
            status_ctes(&mut sql, Token::Param(7), after_nodes);
            ", (SELECT count(*) FROM en) AS notified"
        }
        Beside::Folder => {
            folder_cte(&mut sql, Token::Param(7), Token::Param(8), after_nodes);
            ""
        }
        Beside::Party { .. } => {
            party_ctes(
                &mut sql,
                Token::Param(8),
                Token::Param(22),
                after_nodes + 1,
                Token::Text("v"),
            );
            ""
        }
        Beside::Nothing => "",
    };
    outbox_cte(
        &mut sql,
        Token::Param(6),
        Token::Param(7),
        (Token::Param(31), Token::Param(22)),
        Token::Text("v"),
    );
    reservation_cte(&mut sql, Token::Param(32));
    intake_ctes(&mut sql, fence, intake);
    // NOTE: our own design (#7664), a write proven at its own snapshot names it, so the
    // request's later writes check their fences against the snapshot the proof held at.
    let notified = if unread {
        ", pg_current_snapshot()::text AS own_snapshot"
    } else {
        notified
    };
    flags_row(&mut sql, "a", (notified, false, intake.is_some()), plan);
    sql.finish()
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
/// [`ehr_create::NewEhr`], which every write reads from; when `fence`,
/// the fence placeholders of [`fence::held`] lead ([`fence::PARAMS`]).
pub(super) fn set_statement(
    members: &[SetMember<'_>],
    plan: &SharedPlan,
    (fence, create, intake): (bool, bool, Option<FindOrStore>),
) -> String {
    let n = members.len();
    let stride = MEMBER_SCALARS + crate::storage::node_write::node_array_count();
    let base = |i: usize| 13 + i * stride;
    let mut next_episodes = base(n);
    let (lead, from) = match create.then(|| ehr_create::first(members, base(n))) {
        Some(first) => (Lead::Create { first }, "ne"),
        None => (Lead::Content, "g"),
    };
    let targets: Vec<(Token, Token)> = (0..n)
        .filter(|_| !create)
        .map(|i| (Token::Param(base(i) + 5), Token::Param(base(i) + 25)))
        .collect();
    let firsts: Vec<usize> = std::iter::once(7).chain((0..n).map(base)).collect();
    let (mut sql, checks) = opened(fence, intake, false);
    guard_ctes(
        &mut sql,
        Token::Param(2),
        &targets,
        Token::Param(6),
        ((Token::Param(3), Token::Param(4)), lead, checks),
    );
    plan.ctes(&mut sql, &firsts, ", ");
    sql.push(", ");
    audit_cte(
        &mut sql,
        Token::Text("ca"),
        7,
        (Token::Param(6), Token::Text(from)),
        plan.audit(0),
    );
    sql.push(
        ", c AS ( INSERT INTO contribution (id, ehr_id, commit_audit_id) \
         SELECT ",
    )
    .param(1)
    .push(", ")
    .param(2)
    .push(", ca.id FROM ca RETURNING id )");
    for (i, member) in members.iter().enumerate() {
        let b = base(i);
        let placement = head_upsert::Placement::of(&member.version);
        let episodes = next_episodes;
        if placement == head_upsert::Placement::Placed {
            next_episodes += 1;
        }
        sql.push(", ");
        audit_cte(
            &mut sql,
            Token::Named("a", Some(i), ""),
            b,
            (Token::Param(6), Token::Text("c")),
            plan.audit(i + 1),
        );
        commit::text::version_ctes(
            &mut sql,
            Some(i),
            [
                Token::Param(2),
                Token::Text("c.id"),
                Token::Named("a", Some(i), ".id"),
                Token::Named("a", Some(i), ", c"),
            ],
            b + 5,
            (b + MEMBER_SCALARS, placement, episodes, create),
        );
    }
    outbox_cte(
        &mut sql,
        Token::Param(1),
        Token::Param(2),
        (Token::Param(5), Token::Param(6)),
        Token::Text("c"),
    );
    reservation_cte(&mut sql, Token::Param(12));
    intake_ctes(&mut sql, fence, intake);
    flags_row(&mut sql, "ca", ("", create, intake.is_some()), plan);
    sql.finish()
}
