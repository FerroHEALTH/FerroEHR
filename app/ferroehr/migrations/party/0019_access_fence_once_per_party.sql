-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a transaction raises each party's access fence once (#7171).
--
-- The binding tables raise the fence of the parties a changed row names from
-- a row trigger, and each raise updated the party's access_fence_party row,
-- so a statement that changed many rows of one party updated that row once a
-- row, each update a row version the next had to pass: the statement's time
-- grew with the square of its rows for one party. A raise now leaves the row
-- as it is when the running transaction already raised it: the fence then
-- holds this transaction's id and a revision the copies have not seen, and
-- the clinical door already holds both, so the change is fenced as before.
-- A rolled-back savepoint takes its raise with it, and the next row raises
-- again. The trigger, its arguments and its one statement a row are
-- unchanged.
--
-- No openEHR spec governs the copies or their fences: our own design
-- (PostgreSQL 19, INSERT, ON CONFLICT DO UPDATE ... WHERE).
--
-- Runs with search_path = party, ext, public.

CREATE OR REPLACE FUNCTION access_fence_noted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
DECLARE
    keys      bytea[];
    revisions bigint[];
    xacts     xid8[];
BEGIN
    IF current_setting('ferroehr.fence_everyone', true) IS NOT DISTINCT FROM pg_current_xact_id()::text THEN
        RETURN NULL;
    END IF;
    IF TG_OP = 'TRUNCATE' OR TG_TABLE_NAME = 'binding_key_space' THEN
        PERFORM set_config('ferroehr.fence_everyone', pg_current_xact_id()::text, true),
                access_fence_raise(ARRAY['00000000-0000-0000-0000-000000000000'::uuid]);
        RETURN NULL;
    END IF;
    WITH raised AS (
        INSERT INTO access_fence_party AS f (party_id, revision, xact, copied)
        SELECT DISTINCT (r ->> c)::uuid, 1, pg_current_xact_id(),
               CASE WHEN (SELECT m.door FROM access_fence_mode m) THEN 1 ELSE 0 END
          FROM unnest(TG_ARGV) c,
               LATERAL (VALUES (to_jsonb(OLD)), (to_jsonb(NEW))) v (r)
         WHERE r ->> c IS NOT NULL
        ON CONFLICT (party_id) DO UPDATE
           SET revision = f.revision + 1, xact = EXCLUDED.xact,
               copied = CASE WHEN EXCLUDED.copied > 0 THEN f.revision + 1 ELSE f.copied END
         WHERE f.xact IS DISTINCT FROM EXCLUDED.xact
        RETURNING f.party_id, f.revision, f.xact, f.copied = f.revision AS door)
    SELECT array_agg(access_fence_digest(r.party_id)) FILTER (WHERE r.door),
           array_agg(r.revision) FILTER (WHERE r.door), array_agg(r.xact) FILTER (WHERE r.door)
      INTO keys, revisions, xacts
      FROM raised r;
    IF keys IS NOT NULL THEN
        EXECUTE 'SELECT clinical_door.raise_fences($1, $2, $3, m.epoch, m.epoch_order) FROM party.access_fence_mode m'
          USING keys, revisions, xacts;
    END IF;
    RETURN NULL;
END;
$$;
