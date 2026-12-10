-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: search_tokens_of on PostgreSQL 18 (#7435).
--
-- The body 0011 writes stores the tokens and shared sets it does not hold
-- with ON CONFLICT DO SELECT, which PostgreSQL 19 added (PostgreSQL 19 docs,
-- "INSERT"). On 18 this file replaces it with ON CONFLICT DO NOTHING, each
-- insert a statement of its own: an insert waits for a concurrent writer of
-- the same row, and every later statement of the function takes a snapshot
-- under READ COMMITTED that holds that row (PostgreSQL 18 docs, "Transaction
-- Isolation", Read Committed). On 19 the file changes nothing. The new body is
-- created through EXECUTE, as PL/pgSQL parses every statement of a body it
-- validates and 18 cannot parse DO SELECT. The signature, rows, ordering and
-- grants are unchanged.
--
-- No openEHR spec governs audit storage: our own design.

DO $outer$
BEGIN
    IF pg_catalog.current_setting('server_version_num')::integer >= 190000 THEN
        RETURN;
    END IF;
    EXECUTE $create$
CREATE OR REPLACE FUNCTION audit.search_tokens_of(p_record integer[], p_parameter text[], p_system text[],
                                       p_code text[], p_shared boolean[], p_records integer)
    RETURNS TABLE (record integer, tokens text)
    LANGUAGE plpgsql VOLATILE
    SET search_path = audit, pg_catalog
    AS $$
#variable_conflict use_column
BEGIN
    PERFORM pg_catalog.pg_advisory_xact_lock_shared(pg_catalog.hashtext('audit.audit_search_token'), 0);
    INSERT INTO audit.audit_search_token (parameter, system, code, digest)
    SELECT DISTINCT k.parameter, k.system, k.code, k.digest
    FROM (SELECT i.parameter, i.system, i.code,
                 audit.search_token_digest(i.parameter, i.system, i.code) AS digest
          FROM unnest(p_parameter, p_system, p_code) AS i(parameter, system, code)) k
    WHERE NOT EXISTS (SELECT FROM audit.audit_search_token h WHERE h.digest = k.digest)
    ORDER BY k.digest
    ON CONFLICT (digest) DO NOTHING;
    IF EXISTS (SELECT FROM unnest(p_parameter, p_system, p_code) AS i(parameter, system, code)
               WHERE NOT EXISTS (SELECT FROM audit.audit_search_token t
                                 WHERE t.digest = audit.search_token_digest(i.parameter, i.system, i.code))) THEN
        RAISE EXCEPTION 'a search token of the write is not stored';
    END IF;
    WITH input AS (
        SELECT i.rec, i.shared, audit.search_token_digest(i.parameter, i.system, i.code) AS digest
        FROM unnest(p_record, p_parameter, p_system, p_code, p_shared)
             AS i(rec, parameter, system, code, shared)
    ), per AS (
        SELECT i.rec, array_agg(t.id ORDER BY t.id) AS shared_ids
        FROM input i JOIN audit.audit_search_token t ON t.digest = i.digest
        WHERE i.shared GROUP BY i.rec
    ), wanted AS (
        SELECT DISTINCT p.shared_ids AS set_tokens FROM per p
    )
    INSERT INTO audit.audit_search_set (tokens, digest)
    SELECT w.set_tokens, audit.search_set_digest(w.set_tokens) FROM wanted w
    WHERE NOT EXISTS (SELECT FROM audit.audit_search_set h WHERE h.tokens = w.set_tokens)
    ORDER BY w.set_tokens
    ON CONFLICT (tokens) DO NOTHING;
    RETURN QUERY
    WITH input AS (
        SELECT i.rec, i.shared, audit.search_token_digest(i.parameter, i.system, i.code) AS digest
        FROM unnest(p_record, p_parameter, p_system, p_code, p_shared)
             AS i(rec, parameter, system, code, shared)
    ), named AS (
        SELECT i.rec, i.shared, t.id FROM input i
        JOIN audit.audit_search_token t ON t.digest = i.digest
    ), per AS (
        SELECT n.rec,
               array_agg(n.id ORDER BY n.id) FILTER (WHERE n.shared) AS shared_ids,
               array_agg(n.id ORDER BY n.id) FILTER (WHERE NOT n.shared) AS own_ids
        FROM named n GROUP BY n.rec
    )
    SELECT g.rec,
           (CASE WHEN p.shared_ids IS NULL THEN coalesce(p.own_ids, '{}'::integer[])
                 ELSE ARRAY[-s.id] || coalesce(p.own_ids, '{}'::integer[]) END)::text
    FROM generate_series(1, p_records) AS g(rec)
    LEFT JOIN per p ON p.rec = g.rec
    LEFT JOIN audit.audit_search_set s ON s.tokens = p.shared_ids
    ORDER BY g.rec;
END;
$$
$create$;
END;
$outer$;
