-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: every statement stores its new search tokens and sets in one order
-- (#7268).
--
-- search_tokens_of inserted the tokens it did not hold in the order its
-- SELECT DISTINCT produced them: by parameter, system and code under a sort,
-- by bucket under a hash aggregate. Two statements whose plans differed could
-- insert two new tokens in opposite orders, each then waiting at the unique
-- index for the token the other had inserted and not committed, a deadlock
-- (PostgreSQL docs, "Explicit Locking", Deadlocks: acquire locks in a
-- consistent order). The tokens are now inserted in digest order and the
-- shared sets in token order, so of any two statements the one that waits
-- holds no row the other wants next. The function's signature, rows and
-- grants are unchanged.
--
-- No openEHR spec governs audit storage: our own design.

CREATE OR REPLACE FUNCTION audit.search_tokens_of(p_record integer[], p_parameter text[], p_system text[],
                                       p_code text[], p_shared boolean[], p_records integer)
    RETURNS TABLE (record integer, tokens text)
    LANGUAGE plpgsql VOLATILE
    SET search_path = audit, pg_catalog
    AS $$
#variable_conflict use_column
BEGIN
    PERFORM pg_catalog.pg_advisory_xact_lock_shared(pg_catalog.hashtext('audit.audit_search_token'), 0);
    RETURN QUERY
    WITH input AS (
        SELECT i.rec, i.parameter, i.system, i.code, i.shared,
               audit.search_token_digest(i.parameter, i.system, i.code) AS digest
        FROM unnest(p_record, p_parameter, p_system, p_code, p_shared)
             AS i(rec, parameter, system, code, shared)
    ), keyed AS (
        SELECT DISTINCT i.parameter, i.system, i.code, i.digest FROM input i
    ), stored_tokens AS (
        INSERT INTO audit.audit_search_token (parameter, system, code, digest)
        SELECT k.parameter, k.system, k.code, k.digest FROM keyed k
        WHERE NOT EXISTS (SELECT FROM audit.audit_search_token h WHERE h.digest = k.digest)
        ORDER BY k.digest
        ON CONFLICT (digest) DO SELECT
        RETURNING id, digest
    ), named AS (
        SELECT i.rec, i.shared, coalesce(n.id, t.id) AS id FROM input i
        LEFT JOIN stored_tokens n ON n.digest = i.digest
        LEFT JOIN audit.audit_search_token t ON t.digest = i.digest
    ), per AS (
        SELECT n.rec,
               array_agg(n.id ORDER BY n.id) FILTER (WHERE n.shared) AS shared_ids,
               array_agg(n.id ORDER BY n.id) FILTER (WHERE NOT n.shared) AS own_ids
        FROM named n GROUP BY n.rec
    ), wanted AS (
        SELECT DISTINCT p.shared_ids AS set_tokens FROM per p WHERE p.shared_ids IS NOT NULL
    ), stored_sets AS (
        INSERT INTO audit.audit_search_set (tokens, digest)
        SELECT w.set_tokens, audit.search_set_digest(w.set_tokens) FROM wanted w
        WHERE NOT EXISTS (SELECT FROM audit.audit_search_set h WHERE h.tokens = w.set_tokens)
        ORDER BY w.set_tokens
        ON CONFLICT (tokens) DO SELECT
        RETURNING id, audit_search_set.tokens AS set_tokens
    ), sets AS (
        SELECT w.set_tokens, coalesce(n.id, h.id) AS id FROM wanted w
        LEFT JOIN stored_sets n ON n.set_tokens = w.set_tokens
        LEFT JOIN audit.audit_search_set h ON h.tokens = w.set_tokens
    )
    SELECT g.rec,
           (CASE WHEN p.shared_ids IS NULL THEN coalesce(p.own_ids, '{}'::integer[])
                 ELSE ARRAY[-s.id] || coalesce(p.own_ids, '{}'::integer[]) END)::text
    FROM generate_series(1, p_records) AS g(rec)
    LEFT JOIN per p ON p.rec = g.rec
    LEFT JOIN sets s ON s.set_tokens = p.shared_ids
    ORDER BY g.rec;
END;
$$;
