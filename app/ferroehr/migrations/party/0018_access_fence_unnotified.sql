-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a raised access fence notifies no one (#7002).
--
-- Where the party domain has its own database, a fence raised outside door
-- mode notified ferroehr_access_fence from the raising statement (#6983).
-- PostgreSQL delivers the notifications of different transactions in the
-- order the transactions committed (PostgreSQL 19, NOTIFY), so every commit
-- that changed a binding row waited on the others. The writer copies its own
-- fences before it returns instead: a request before it answers, and a write
-- outside a request (a refill, a key space's tending, the PMIR applier, the
-- contact erasure sweep) through the service before the call returns, so the
-- copier of each replica only copies what a crash left, at boot and on its
-- timer. The two raising functions keep their owner, their grants and their
-- body otherwise.
--
-- No openEHR spec governs the copies or their fences: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE OR REPLACE FUNCTION access_fence_raise(parties uuid[]) RETURNS void
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
DECLARE
    keys      bytea[];
    revisions bigint[];
    xacts     xid8[];
BEGIN
    WITH raised AS (
        INSERT INTO access_fence_party AS f (party_id, revision, xact, copied)
        SELECT p, 1, pg_current_xact_id(),
               CASE WHEN (SELECT m.door FROM access_fence_mode m) THEN 1 ELSE 0 END
          FROM unnest(parties) p
        ON CONFLICT (party_id) DO UPDATE
           SET revision = f.revision + 1, xact = EXCLUDED.xact,
               copied = CASE WHEN EXCLUDED.copied > 0 THEN f.revision + 1 ELSE f.copied END
        RETURNING f.party_id, f.revision, f.xact, f.copied = f.revision AS door)
    SELECT array_agg(access_fence_digest(r.party_id)) FILTER (WHERE r.door),
           array_agg(r.revision) FILTER (WHERE r.door), array_agg(r.xact) FILTER (WHERE r.door)
      INTO keys, revisions, xacts
      FROM raised r;
    IF keys IS NOT NULL THEN
        EXECUTE 'SELECT clinical_door.raise_fences($1, $2, $3, m.epoch, m.epoch_order) FROM party.access_fence_mode m'
          USING keys, revisions, xacts;
    END IF;
END;
$$;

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


COMMENT ON FUNCTION access_fence_raise(uuid[]) IS 'Raises the access fence of each party for the running transaction: the next revision under the party''s row lock and the transaction''s id; in door mode raises it in the clinical database too (#6851, #7002).';
COMMENT ON FUNCTION access_fence_noted() IS 'Raises the access fences of the parties the named columns of the changed row hold before and after the change, or the sentinel for a TRUNCATE or a key space change (#6851, #7002).';

DROP FUNCTION access_fence_notify();
