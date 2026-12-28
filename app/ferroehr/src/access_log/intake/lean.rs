// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The intake statement of a small batch that brings nothing new (#8471).
//!
//! A read answers once its entry is durable, and a read of a record this
//! server wrote about before names a shared part, a render policy, search tokens
//! and a coding the store holds already. [`LEAN`] writes such entries without the
//! parts of [`PLAIN`](super::PLAIN) that store new ones. It checks every row an
//! entry names and refuses what the store does not hold, as `PLAIN` does; the writer
//! then forgets what it learned and runs `PLAIN`. The rows are the same. No
//! specification governs it: our own design.

use super::IntakeEntry;

/// The most entries [`LEAN`] writes: it reads each column by its subscript,
/// which walks the array from its start, so its cost grows with the square of
/// the batch where [`PLAIN`](super::PLAIN)'s grows with the batch (#7154). The
/// statement lists the positions up to it.
pub const LEAN_MAX: usize = 8;

/// The common table expressions of [`LEAN`], `$gate` closing the entries'
/// source as in `intake_ctes`. The parameters are those of `intake_ctes`, of
/// which it reads `$1`, `$2`, `$3` and `$8`.
///
/// The entries are counted off a list of [`LEAN_MAX`] numbers and not by an
/// `unnest` of `$2`: a generic plan takes an array it does not know for ten
/// rows, so it looked dearer than the plan of each batch and the statement
/// was planned at every write (`PostgreSQL` 18, "PREPARE", Notes).
macro_rules! lean_ctes {
    ($gate:expr) => {
        concat!(
            "own_xid AS MATERIALIZED (SELECT pg_catalog.pg_current_xact_id() AS taken), \
     u AS MATERIALIZED ( \
       SELECT o.n, \
              coalesce(encode(($3::bytea[])[o.b + 4], 'hex')::uuid, ($1::text[])[o.t + 2]::uuid) AS uid, \
              ($1::text[])[o.t + 3]::timestamptz AS time_recorded, \
              ($1::text[])[o.t + 4] AS content, \
              ($3::bytea[])[o.b + 2] AS shared, \
              ($3::bytea[])[o.b + 3] AS content_digest, \
              coalesce(encode(($3::bytea[])[o.b + 5], 'hex')::uuid, \
                       audit.access_log_canonical_uuid(($1::text[])[o.t + 5])) AS ehr_id, \
              coalesce(($1::text[])[o.t + 6], \
                       encode(($3::bytea[])[o.b + 6], 'hex')::uuid::text) AS party_id, \
              ($1::text[])[o.t + 7]::date AS retain_until, \
              audit.access_log_coding_key(($1::text[])[o.t + 8], ($1::text[])[o.t + 9], \
                                          ($1::text[])[o.t + 10], ($1::text[])[o.t + 11]) AS coding, \
              ($1::text[])[o.t + 12] AS event_action, o.v AS event_outcome, \
              ($1::text[])[o.t + 13] AS principal, ($1::text[])[o.t + 14] AS patient_id, \
              ($1::text[])[o.t + 15] AS resource_id, \
              coalesce(($1::text[])[o.t + 16], \
                       encode(($3::bytea[])[o.b + 7], 'hex')::uuid::text) AS request_id, \
              ($1::text[])[o.t + 17] AS client_ip, \
              (($1::text[])[o.t + 18] IS NOT NULL OR ($3::bytea[])[o.b + 8] IS NOT NULL) AS classified, \
              coalesce(encode(($3::bytea[])[o.b + 8], 'hex')::uuid, \
                       audit.access_log_canonical_uuid(($1::text[])[o.t + 18])) AS classified_ehr, \
              ($1::text[])[o.t + 19]::integer[] AS tokens, \
              ($3::bytea[])[o.b + 1] AS render_policy \
         FROM (SELECT ($2::smallint[])[s.n] AS v, s.n, (s.n - 1) * 19 AS t, (s.n - 1) * 8 AS b \
                 FROM (VALUES (1), (2), (3), (4), (5), (6), (7), (8)) AS s (n) \
                WHERE s.n <= cardinality($2::smallint[])) o",
            $gate,
            "), \
     lk AS MATERIALIZED ( \
       SELECT pg_catalog.pg_advisory_xact_lock_shared(pg_catalog.hashtext('audit.audit_search_token'), 0) \
        WHERE EXISTS (SELECT FROM u WHERE u.tokens IS NOT NULL)), \
     tg AS MATERIALIZED ( \
       SELECT coalesce(pg_catalog.pg_sequence_last_value( \
                'audit.audit_search_token_epoch'::regclass), 0) AS generation FROM lk), \
     gcheck AS MATERIALIZED ( \
       SELECT CASE WHEN EXISTS (SELECT FROM u WHERE u.tokens IS NOT NULL) \
                    AND (SELECT tg.generation FROM tg) IS DISTINCT FROM $8::bigint \
                   THEN audit.access_log_intake_unknown('search token generation', \
                            $8::bigint::text, false) END AS refused), \
     written AS ( \
       INSERT INTO audit.access_log_entry (uid, time_recorded, content, shared, \
         content_digest, ehr_id, party_id, retain_until, coding, event_action, event_outcome, \
         principal, patient_id, resource_id, request_id, client_ip, classified, \
         render_policy_id, search_tokens) \
       SELECT u.uid, u.time_recorded, u.content, \
              CASE WHEN u.shared IS NULL THEN NULL \
                   WHEN (SELECT held.retain_until FROM audit.access_log_shared held \
                          WHERE held.digest = u.shared) \
                        >= greatest(coalesce(u.retain_until, 'infinity'::date), current_date) \
                   THEN u.shared \
                   ELSE audit.access_log_intake_unknown('shared part', encode(u.shared, 'hex'), \
                            false) END, \
              u.content_digest, u.ehr_id, u.party_id, u.retain_until, \
              CASE WHEN u.coding IS NOT NULL \
                   THEN coalesce((SELECT coded.key FROM audit.access_log_coding coded \
                                   WHERE coded.key = u.coding), \
                                 octet_length(audit.access_log_intake_unknown( \
                                     'coding', u.coding::text, false))) END, \
              u.event_action, u.event_outcome, u.principal, u.patient_id, u.resource_id, \
              u.request_id, u.client_ip, \
              CASE WHEN NOT u.classified THEN false \
                   WHEN u.classified_ehr IS NOT DISTINCT FROM u.ehr_id THEN true \
                   ELSE audit.access_log_intake_classified_elsewhere() END, \
              CASE WHEN u.render_policy IS NOT NULL \
                   THEN coalesce((SELECT policy.id FROM audit.audit_render_policy policy \
                                   WHERE policy.digest = u.render_policy), \
                                 octet_length(audit.access_log_intake_unknown( \
                                     'render policy', encode(u.render_policy, 'hex'), false))) END, \
              CASE WHEN u.render_policy IS NOT NULL \
                   THEN coalesce(pg_catalog.array_sort(u.tokens), '{}') END \
         FROM own_xid CROSS JOIN gcheck CROSS JOIN u \
        ORDER BY u.n)"
        )
    };
}

/// The write of at most [`LEAN_MAX`] entries whose shared parts, search
/// tokens and codings the writers know the store holds, on every server.
///
/// It binds what [`PLAIN`](super::PLAIN) binds and answers no row, since it
/// resolves no token.
pub const LEAN: &str = concat!(
    "WITH ",
    lean_ctes!(""),
    " SELECT NULL::integer, NULL::integer[], NULL::bigint WHERE false"
);

/// The coded action and result of an entry, whose row of
/// `audit.access_log_coding` the entry names: the action's terminology and
/// code, then the result's.
pub(super) type Coding<'e> = [Option<&'e str>; 4];

/// The most codings [`Codings`] remembers; an entry of any other takes
/// [`PLAIN`](super::PLAIN).
const CODINGS: usize = 64;

/// The codings the writers learned the store holds, which it never deletes:
/// an operation's action with its outcome, so a handful.
#[derive(Debug, Default)]
pub(super) struct Codings(Vec<[Option<String>; 4]>);

impl Codings {
    /// Whether `coding` is known stored; an entry that names none needs none.
    pub(super) fn holds(&self, coding: &Coding<'_>) -> bool {
        coding.iter().all(Option::is_none)
            || self.0.iter().any(|known| {
                known
                    .iter()
                    .map(Option::as_deref)
                    .eq(coding.iter().copied())
            })
    }

    /// Learns `coding`, which a committed statement stored or found.
    pub(super) fn learn(&mut self, coding: &Coding<'_>) {
        if self.0.len() < CODINGS && !self.holds(coding) {
            self.0.push(coding.map(|text| text.map(str::to_owned)));
        }
    }

    /// Whether any coding is known.
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl IntakeEntry {
    /// The coding the entry's row names.
    pub(super) fn coding(&self) -> Coding<'_> {
        [
            self.derived.action_terminology.as_deref(),
            self.derived.action_code.as_deref(),
            self.derived.result_terminology.as_deref(),
            self.derived.result_code.as_deref(),
        ]
    }
}

/// Whether [`LEAN`] writes `entries`: a small batch with no member, whose
/// tokens and codings are `settled` ([`super::tokens::Batch`]) and which
/// sends `parts` shared parts, none.
pub(super) fn takes(entries: &[IntakeEntry], settled: bool, parts: usize) -> bool {
    settled
        && parts == 0
        && entries.len() <= LEAN_MAX
        && entries.iter().all(|entry| entry.members.is_empty())
}
