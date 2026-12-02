// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statement texts of a guarded commit ([`super::commit_set`],
//! [`commit::Folded::Guarded`]). No openEHR spec
//! governs the SQL: our own design.

use super::{Beside, DIRECTORY_SLOT_LOCK, SetMember};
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
    /// at `$first + 1` and its head at `$first + 2`.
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

impl Lead {
    /// What a create of EHR `ehr` at `time` adds to its gate, else nothing.
    fn creates(self, ehr: &str, time: &str) -> (String, &'static str, String) {
        match self {
            Self::Create { first } => ehr_create::requirements(ehr, first, time),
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
/// access fences of [`fence::HELD`] (#6851). `g` holds a row only when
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
        Lead::Create { .. } => (ehr_create::LEAD.to_owned(), "true", true, ""),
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
    let fence_held = if fence { fence::HELD } else { "true" };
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

/// The directory slot requirement of a [`Lead::Directory`] statement in EHR
/// `ehr`, which joins its tip requirement: the highest rank and the slot's
/// head as its gate read found them ([`super::DirectorySlot`]), read by
/// `directory_slot_held` once its argument took the EHR's
/// [`super::DIRECTORY_SLOT_LOCK`]; `true` otherwise.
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
/// mark, as [`commit::write_outbox`] writes it; the party domain holds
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

/// The statement text of [`commit::Folded::Guarded`].
///
/// The parameters of [`commit::Folded::Standalone`] up to `$27`, then
/// `$28` the expected head ordinal, `$29` the policy revision, `$30` the
/// definition revision, `$31` the outbox envelope, `$32` the audit
/// reservation and the node arrays from `$33`; then the columns of
/// [`status_ctes`], a [`super::DirectorySlot`], or the key-space flag and reverse
/// targets of [`party_ctes`]; then the episodes `placement` writes; and last,
/// when `fence`, the digests and revision of [`fence::HELD`].
/// Every insert reads from the one before it, so nothing is written unless
/// every requirement holds; the last row names a flag per requirement.
pub(in crate::storage::version_repo) fn statement(
    beside: Beside,
    placement: head_upsert::Placement,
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
        rendered(|sql| commit::text::version_ctes(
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
    if fence { fence::leading(&text) } else { text }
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
/// the fence markers of [`fence::HELD`] lead ([`fence::leading`]).
pub(super) fn set_statement(
    members: &[SetMember<'_>],
    plan: &SharedPlan,
    (fence, create): (bool, bool),
) -> String {
    use std::fmt::Write as _;
    let n = members.len();
    let stride = MEMBER_SCALARS + crate::storage::node_write::node_array_count();
    let base = |i: usize| 13 + i * stride;
    let mut next_episodes = base(n);
    let (lead, from) = match create.then(|| ehr_create::first(members, base(n))) {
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
        let placement = head_upsert::Placement::of(&member.version);
        let episodes = next_episodes;
        if placement == head_upsert::Placement::Placed {
            next_episodes += 1;
        }
        let _ = write!(
            sql,
            ", {}{}",
            audit_cte(&format!("a{i}"), b, "$6", "c", plan.audit(i + 1)),
            rendered(|sql| commit::text::version_ctes(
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
            &ehr_create::row(rendered(|sql| plan.learned_column(sql)), create)
        )
    );
    if fence { fence::leading(&sql) } else { sql }
}
