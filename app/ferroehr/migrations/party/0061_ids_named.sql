-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the ids a stored body names, in one form (#8785).
--
-- A party is named by the id of a PARTY_REF (the source or target of a
-- PARTY_RELATIONSHIP, one that a party holds within itself included) or by the id of
-- the DV_IDENTIFIER in covers_for. The root of the id names it (root or
-- root::extension), without regard to case, as crate::party_binding::derive::container
-- reads it. ids_named gives each such root that is a UUID once, in lower case. An id
-- that only contains a UUID names none.
--
-- It is the one owner of that reading: crate::storage::erasure finds by it what names a
-- party. It gives more than the parties (any id of the body), so a reader checks the
-- member it means in the body.
--
-- NEVER replace this function: 0062 and 0063 index its result, and PostgreSQL rebuilds
-- no index when the function behind it changes (PostgreSQL 18, CREATE INDEX). Another
-- reading is a new function with indexes of its own.
--
-- No openEHR spec governs the index: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE FUNCTION ids_named(p_body text) RETURNS uuid[]
    LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
    RETURN (
        SELECT coalesce(array_agg(DISTINCT r.root::uuid), '{}'::uuid[])
          FROM jsonb_path_query(p_body::jsonb, '$.**.id') AS i (id),
               LATERAL (SELECT lower(split_part(
                   CASE jsonb_typeof(i.id) WHEN 'object' THEN i.id ->> 'value'
                                           WHEN 'string' THEN i.id #>> '{}' END,
                   '::', 1))) AS r (root)
         WHERE r.root ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$');
COMMENT ON FUNCTION ids_named(text) IS 'The root of each id a canonical body names, where it is a UUID, once and in lower case. Two indexes hold its result: never replace it, add another function with indexes of its own. Our own design (#8785).';

-- PUBLIC holds EXECUTE by default, which would reach across the domains.
REVOKE ALL ON FUNCTION ids_named(text) FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION ids_named(text) TO ferroehr_party, ferroehr_party_reader;
    END IF;
END
$$;
