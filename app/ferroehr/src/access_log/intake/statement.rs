// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The text of the intake statement: its common table expressions, those
//! that resolve the search tokens on each server, and those that write a
//! grouped entry's members (#7667). No openEHR spec governs audit storage:
//! our own design.

/// The intake's common table expressions with `$tokens`, those that resolve
/// the batch's search tokens into `tok (record, tokens)`, and `$gate` closing
/// the entries' and the tokens' sources: empty, or the condition a statement
/// that writes beside them holds them to. With `grouped` they also write the
/// members of the batch's grouped entries, `$9` to `$14` (`Members`), and with
/// `parties` those of a batch in which one names a party, by `$15` too.
macro_rules! intake_ctes {
    ($tokens:expr, $gate:expr) => {
        intake_ctes!(@ $tokens, $gate, "", "", "EXISTS (SELECT FROM u WHERE u.c22 IS NOT NULL)", "",
            "RETURNING id)", "")
    };
    ($tokens:expr, $gate:expr, grouped) => {
        intake_ctes!($tokens, $gate, members_cte!("NULL::text", "", ""))
    };
    ($tokens:expr, $gate:expr, parties) => {
        intake_ctes!($tokens, $gate, members_cte!("m.class", ", $15::text[]", ", class"))
    };
    ($tokens:expr, $gate:expr, $members:expr) => {
        intake_ctes!(@ $tokens, $gate, $members,
            " OR EXISTS (SELECT FROM mm WHERE mm.known IS NOT NULL)",
            "(EXISTS (SELECT FROM u WHERE u.c22 IS NOT NULL) \
              OR EXISTS (SELECT FROM mm WHERE mm.known IS NOT NULL))",
            " UNION ALL \
               SELECT cardinality($2::smallint[]) + mm.k, k.id \
                 FROM mm CROSS JOIN unnest(mm.known) AS k(id)",
            members_returning!(),
            members_insert!("et.tokens", "LEFT JOIN etok et \
                ON et.record = cardinality($2::smallint[]) + mm.k"))
    };
    (@ $tokens:expr, $gate:expr, $mm:expr, $locks:expr, $indexed:expr, $known:expr,
     $returning:expr, $insert:expr) => {
        concat!(
            "own_xid AS MATERIALIZED (SELECT pg_catalog.pg_current_xact_id() AS taken), \
     u AS MATERIALIZED ( \
       SELECT CASE t.v[1] WHEN 'E' THEN 'ACCESS_LOG_ENTRY' WHEN 'T' THEN 'ACCESS_LOG_TOMBSTONE' \
                   ELSE t.v[1] END AS c1, \
              coalesce(t.v[2], encode(b.v[4], 'hex')::uuid::text) AS c2, t.v[3] AS c3, \
              t.v[4] AS c4, b.v[2] AS c5, b.v[3] AS c6, \
              coalesce(t.v[5], encode(b.v[5], 'hex')::uuid::text) AS c7, \
              coalesce(t.v[6], encode(b.v[6], 'hex')::uuid::text) AS c8, \
              t.v[7] AS c9, t.v[8] AS c10, t.v[9] AS c11, \
              t.v[10] AS c12, t.v[11] AS c13, t.v[12] AS c14, o.v AS c15, t.v[13] AS c16, \
              t.v[14] AS c17, t.v[15] AS c18, \
              coalesce(t.v[16], encode(b.v[7], 'hex')::uuid::text) AS c19, t.v[17] AS c20, \
              coalesce(t.v[18], encode(b.v[8], 'hex')::uuid::text) AS c21, \
              t.v[19]::integer[] AS c22, b.v[1] AS c23, o.n \
         FROM unnest($2::smallint[]) WITH ORDINALITY AS o (v, n) \
         LEFT JOIN (SELECT (x.i - 1) / 19 + 1 AS n, array_agg(x.v ORDER BY x.i) AS v \
                      FROM unnest($1::text[]) WITH ORDINALITY AS x (v, i) GROUP BY 1) t \
                ON t.n = o.n \
         LEFT JOIN (SELECT (y.i - 1) / 8 + 1 AS n, array_agg(y.v ORDER BY y.i) AS v \
                      FROM unnest($3::bytea[]) WITH ORDINALITY AS y (v, i) GROUP BY 1) b \
                ON b.n = o.n",
            $gate,
            "), ",
            $mm,
            "     lk AS MATERIALIZED ( \
       SELECT pg_catalog.pg_advisory_xact_lock_shared(pg_catalog.hashtext('audit.audit_search_token'), 0) \
        WHERE cardinality($7::text[]) > 0 OR EXISTS (SELECT FROM u WHERE u.c22 IS NOT NULL)",
            $locks,
            "), \
     tin AS ( \
       SELECT z.v[2]::integer AS rec, z.v[3] AS parameter, z.v[4] AS system, z.v[5] AS code, \
              z.v[6]::boolean AS shared, z.v[1]::bigint AS entry, z.k, \
              audit.search_token_digest(z.v[3], z.v[4], z.v[5]) AS digest \
         FROM (SELECT (x.i - 1) / 6 AS k, array_agg(x.v ORDER BY x.i) AS v \
                 FROM unnest($7::text[]) WITH ORDINALITY AS x (v, i) GROUP BY 1) z",
            $gate,
            "), ",
            $tokens,
            "     tg AS MATERIALIZED ( \
       SELECT ",
            crate::search_token_epoch::token_epoch!(),
            " AS generation FROM lk), \
     gcheck AS MATERIALIZED ( \
       SELECT CASE WHEN ",
            $indexed,
            " AND (SELECT tg.generation FROM tg) IS DISTINCT FROM $8::bigint \
                   THEN audit.access_log_intake_unknown('search token generation', \
                            $8::bigint::text, false) END AS refused), \
     etok AS ( \
       SELECT a.record, array_agg(a.id ORDER BY a.id) AS tokens \
         FROM (SELECT ue.record, x.id \
                 FROM (SELECT DISTINCT i.entry AS record, i.rec AS unit FROM tin i) ue \
                 JOIN tok ON tok.record = ue.unit CROSS JOIN unnest(tok.tokens) AS x(id) \
               UNION ALL \
               SELECT u.n, k.id FROM u CROSS JOIN unnest(u.c22) AS k(id)",
            $known,
            ") a \
        GROUP BY a.record), \
     held_parts AS ( \
       SELECT s.digest, s.retain_until FROM audit.access_log_shared s \
        WHERE s.digest IN (SELECT DISTINCT u.c5 FROM u WHERE u.c5 IS NOT NULL)), \
     needed AS ( \
       SELECT u.c5 AS digest, \
              greatest(max(coalesce(u.c9::date, 'infinity'::date)), current_date) AS until \
         FROM u WHERE u.c5 IS NOT NULL GROUP BY u.c5), \
     batch AS (SELECT b.digest, b.content \
                 FROM unnest($5::bytea[], $6::text[]) AS b(digest, content)), \
     carried AS ( \
       INSERT INTO audit.access_log_shared (digest, content, retain_until) \
       SELECT b.digest, b.content, n.until FROM batch b JOIN needed n ON n.digest = b.digest \
        ORDER BY b.digest \
       ON CONFLICT (digest) DO UPDATE SET retain_until = excluded.retain_until \
        WHERE audit.access_log_shared.retain_until < excluded.retain_until \
       RETURNING digest), \
     kept AS ( \
       UPDATE audit.access_log_shared s SET retain_until = n.until \
         FROM needed n JOIN held_parts h ON h.digest = n.digest \
        WHERE s.digest = n.digest AND s.retain_until < n.until \
          AND n.digest NOT IN (SELECT b.digest FROM batch b) \
       RETURNING s.digest), \
     coding AS ( \
       INSERT INTO audit.access_log_coding (key, action_terminology, action_code, \
         result_terminology, result_code) \
       SELECT DISTINCT audit.access_log_coding_key(u.c10, u.c11, u.c12, u.c13), \
              u.c10, u.c11, u.c12, u.c13 \
         FROM u WHERE num_nonnulls(u.c10, u.c11, u.c12, u.c13) > 0 \
          AND NOT EXISTS (SELECT FROM audit.access_log_coding k \
                           WHERE k.key = audit.access_log_coding_key(u.c10, u.c11, u.c12, u.c13)) \
        ORDER BY 1 \
       ON CONFLICT (key) DO NOTHING), \
     written AS ( \
       INSERT INTO audit.access_log_entry (uid, time_recorded, content, shared, \
         content_digest, ehr_id, party_id, retain_until, coding, event_action, event_outcome, \
         principal, patient_id, resource_id, request_id, client_ip, classified, \
         render_policy_id, search_tokens) \
       SELECT u.c2::uuid, u.c3::timestamptz, u.c4, \
              CASE WHEN u.c5 IS NOT NULL \
                        AND inbatch.digest IS NULL \
                        AND (held.digest IS NULL \
                             OR (held.retain_until < need.until AND raised.digest IS NULL \
                                 AND audit.access_log_intake_part_gone(encode(u.c5, 'hex')))) \
                   THEN audit.access_log_intake_unknown('shared part', encode(u.c5, 'hex'), \
                            held.digest IS NOT NULL) \
                   ELSE u.c5 END, \
              u.c6, audit.access_log_canonical_uuid(u.c7), u.c8, u.c9::date, \
              audit.access_log_coding_key(u.c10, u.c11, u.c12, u.c13), \
              u.c14, u.c15, u.c16, u.c17, u.c18, u.c19, u.c20, \
              CASE WHEN u.c21 IS NULL THEN false \
                   WHEN audit.access_log_canonical_uuid(u.c21) \
                        IS NOT DISTINCT FROM audit.access_log_canonical_uuid(u.c7) THEN true \
                   ELSE audit.access_log_intake_classified_elsewhere() END, \
              CASE WHEN u.c23 IS NOT NULL AND policy.digest IS NULL \
                   THEN octet_length(audit.access_log_intake_unknown( \
                            'render policy', encode(u.c23, 'hex'), false)) \
                   ELSE policy.id END, \
              CASE WHEN u.c23 IS NOT NULL THEN coalesce(etok.tokens, '{}') END \
         FROM own_xid CROSS JOIN gcheck CROSS JOIN u \
         LEFT JOIN etok ON etok.record = u.n \
         LEFT JOIN held_parts held ON held.digest = u.c5 \
         LEFT JOIN batch inbatch ON inbatch.digest = u.c5 \
         LEFT JOIN needed need ON need.digest = u.c5 \
         LEFT JOIN kept raised ON raised.digest = u.c5 \
         LEFT JOIN audit.audit_render_policy policy ON policy.digest = u.c23 \
        ORDER BY u.n \
       ",
            $returning,
            ", \
     hold AS ( \
       INSERT INTO audit.access_log_hold (entry_id, reserved_by) \
       SELECT w.id, $4::uuid FROM written w WHERE $4::uuid IS NOT NULL ORDER BY w.id)",
            $insert
        )
    };
}

/// The members of a grouped batch as the intake reads them (`Members`):
/// the group's uid, the EHR or party, the lookup flag, the content digest and
/// the result count of each in `$9`, `$10`, `$12`, `$13` and `$14`, and its
/// subject, namespace, known token ids and category content, four texts a
/// member, in `$11`. `$class` reads the class of the party a member names,
/// absent for an EHR's, from the array `$classes` adds as the column `$column`.
macro_rules! members_cte {
    ($class:expr, $classes:expr, $column:expr) => {
        concat!(
            "mm AS MATERIALIZED ( \
       SELECT m.k, m.grp, m.target, ",
            $class,
            " AS class, t.v[1] AS subject, t.v[2] AS ns, t.v[3]::integer[] AS known, \
              t.v[4] AS categories, m.failed, m.digest, m.served \
         FROM unnest($9::uuid[], $10::uuid[], $12::boolean[], $13::bytea[], $14::bigint[]",
            $classes,
            ") \
              WITH ORDINALITY AS m (grp, target, failed, digest, served",
            $column,
            ", k) \
         LEFT JOIN (SELECT (y.i - 1) / 4 + 1 AS k, array_agg(y.v ORDER BY y.i) AS v \
                      FROM unnest($11::text[]) WITH ORDINALITY AS y (v, i) GROUP BY 1) t \
                ON t.k = m.k), "
        )
    };
}

/// What the write of the entries answers for the write of their members.
macro_rules! members_returning {
    () => {
        "RETURNING id, uid, time_recorded, render_policy_id, request_id, resource_id, \
             principal, party_id)"
    };
}

/// The write of each member after its group's entry, at its group's time,
/// with the count and categories of what it served, keyed for the ITI-81
/// search by its own tokens, its group's request id, principal and party,
/// and its EHR or party as the resource it read. `$tokens` are the ids of the
/// member's tokens in order, which `$joined` joins to it.
macro_rules! members_insert {
    ($tokens:expr, $joined:expr) => {
        concat!(", \
     member AS ( \
       INSERT INTO audit.access_log_member (entry_id, time_recorded, ehr_id, party_id, \
         party_class, subject, \
         subject_namespace, lookup_failed, content_digest, result_count, category_content, \
         search_keys) \
       SELECT w.id, w.time_recorded, CASE WHEN mm.class IS NULL THEN mm.target END, \
              CASE WHEN mm.class IS NOT NULL THEN mm.target END, mm.class, mm.subject, mm.ns, mm.failed, mm.digest, mm.served, \
              mm.categories, \
              CASE WHEN w.render_policy_id IS NOT NULL \
                   THEN audit.record_keys(coalesce(", $tokens, ", '{}'), w.request_id, mm.target::text, \
                                          w.principal, w.party_id) END \
         FROM own_xid CROSS JOIN mm JOIN written w ON w.uid = mm.grp ", $joined, " \
        ORDER BY mm.k)")
    };
}

/// The intake statement with `$tokens` (`intake_ctes`), which answers each
/// token unit's ids and the generation they were read in; with `grouped` or
/// `parties` it writes the batch's members too.
macro_rules! intake_statement {
    ($tokens:expr $(, $grouped:ident)?) => {
        concat!(
            "WITH ",
            intake_ctes!($tokens, "" $(, $grouped)?),
            " SELECT t.record, t.tokens, (SELECT tg.generation FROM tg) FROM tok t \
             ORDER BY t.record"
        )
    };
}

/// The token CTEs of the intake on `PostgreSQL` 19 (`PLAIN`).
macro_rules! tokens_19 {
    () => {
        "tstored AS ( \
       INSERT INTO audit.audit_search_token (parameter, system, code, digest) \
       SELECT DISTINCT ON (t.digest) t.parameter, t.system, t.code, t.digest \
         FROM tin t CROSS JOIN lk ORDER BY t.digest \
       ON CONFLICT (digest) DO SELECT RETURNING id, digest), \
     tper AS ( \
       SELECT i.rec, array_agg(s.id ORDER BY s.id) FILTER (WHERE i.shared) AS shared_ids, \
              array_agg(s.id ORDER BY s.id) FILTER (WHERE NOT i.shared) AS own_ids \
         FROM tin i JOIN tstored s ON s.digest = i.digest GROUP BY i.rec), \
     tsets AS ( \
       INSERT INTO audit.audit_search_set (tokens, digest) \
       SELECT DISTINCT p.shared_ids, audit.search_set_digest(p.shared_ids) \
         FROM tper p WHERE p.shared_ids IS NOT NULL ORDER BY 1 \
       ON CONFLICT (tokens) DO SELECT RETURNING id, audit_search_set.tokens AS set_tokens), \
     tok AS ( \
       SELECT p.rec AS record, \
              CASE WHEN p.shared_ids IS NULL THEN coalesce(p.own_ids, '{}'::integer[]) \
                   ELSE ARRAY[-s.id] || coalesce(p.own_ids, '{}'::integer[]) END AS tokens \
         FROM tper p LEFT JOIN tsets s ON s.set_tokens = p.shared_ids), "
    };
}

/// The token CTEs of the intake on `PostgreSQL` 18 (`PLAIN_18`).
macro_rules! tokens_18 {
    () => {
        "tok AS MATERIALIZED ( \
       SELECT t.record, t.tokens::integer[] AS tokens \
         FROM (SELECT array_agg(i.rec ORDER BY i.entry, i.k) AS rec, \
                      array_agg(i.parameter ORDER BY i.entry, i.k) AS parameter, \
                      array_agg(i.system ORDER BY i.entry, i.k) AS system, \
                      array_agg(i.code ORDER BY i.entry, i.k) AS code, \
                      array_agg(i.shared ORDER BY i.entry, i.k) AS shared, max(i.rec) AS units \
                 FROM tin i HAVING count(*) > 0) a \
        CROSS JOIN LATERAL audit.search_tokens_of(a.rec, a.parameter, a.system, a.code, a.shared, \
                                                  a.units) t), "
    };
}
