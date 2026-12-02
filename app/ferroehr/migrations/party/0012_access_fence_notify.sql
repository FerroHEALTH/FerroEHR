-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a raised access fence notifies every replica's copier (#6983).
--
-- Where the party domain has its own database, the service copies the
-- fences the clinical database has not seen. A change that raised fences
-- copies its own before it answers; this notification only wakes the copier
-- of every replica for what another replica's change or a crash left, in
-- place of reading the store once a second. The two functions that raise a
-- fence send it from the statement that raises it, through
-- access_fence_notify, which runs only for a fence raised outside door mode;
-- the statement reads the count of notifications sent in its one row, so a
-- raise in door mode runs no statement more. PostgreSQL delivers a NOTIFY only when the notifying
-- transaction commits, so a rolled-back raise wakes no one, and folds
-- identical notifications of one transaction into one (PostgreSQL 19,
-- NOTIFY). The payload is empty: no party, digest or revision leaves the
-- party database. A fence raised in door mode, where the party domain shares
-- the clinical database and the commit raises the fence there itself, sends
-- nothing. Each function keeps its owner, its grants and its body otherwise.
--
-- No openEHR spec governs the copies or their fences: our own design.
--
-- Runs with search_path = party, ext, public.

-- Notifies every replica's copier, with an empty payload. Called only from
-- a statement that raised a fence outside door mode, so a raise in door mode
-- runs it never.
CREATE FUNCTION access_fence_notify() RETURNS void
    LANGUAGE sql VOLATILE
    SET search_path = pg_catalog
    RETURN pg_notify('ferroehr_access_fence', '');
COMMENT ON FUNCTION access_fence_notify() IS 'Notifies ferroehr_access_fence with an empty payload, for the copier of every replica; called by a raise outside door mode (#6983).';

CREATE OR REPLACE FUNCTION access_fence_raise(parties uuid[]) RETURNS void
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
DECLARE
    keys      bytea[];
    revisions bigint[];
    xacts     xid8[];
    sent      bigint;
BEGIN
    WITH raised AS (
        INSERT INTO access_fence_party AS f (party_id, revision, xact, copied)
        SELECT p, 1, pg_current_xact_id(),
               CASE WHEN (SELECT m.door FROM access_fence_mode m) THEN 1 ELSE 0 END
          FROM unnest(parties) p
        ON CONFLICT (party_id) DO UPDATE
           SET revision = f.revision + 1, xact = EXCLUDED.xact,
               copied = CASE WHEN EXCLUDED.copied > 0 THEN f.revision + 1 ELSE f.copied END
        RETURNING f.party_id, f.revision, f.xact, f.copied = f.revision AS door),
    notified AS (
        SELECT party.access_fence_notify() FROM raised r WHERE NOT r.door LIMIT 1)
    SELECT array_agg(access_fence_digest(r.party_id)) FILTER (WHERE r.door),
           array_agg(r.revision) FILTER (WHERE r.door), array_agg(r.xact) FILTER (WHERE r.door),
           (SELECT count(*) FROM notified)
      INTO keys, revisions, xacts, sent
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
    sent      bigint;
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
        RETURNING f.party_id, f.revision, f.xact, f.copied = f.revision AS door),
    notified AS (
        SELECT party.access_fence_notify() FROM raised r WHERE NOT r.door LIMIT 1)
    SELECT array_agg(access_fence_digest(r.party_id)) FILTER (WHERE r.door),
           array_agg(r.revision) FILTER (WHERE r.door), array_agg(r.xact) FILTER (WHERE r.door),
           (SELECT count(*) FROM notified)
      INTO keys, revisions, xacts, sent
      FROM raised r;
    IF keys IS NOT NULL THEN
        EXECUTE 'SELECT clinical_door.raise_fences($1, $2, $3, m.epoch, m.epoch_order) FROM party.access_fence_mode m'
          USING keys, revisions, xacts;
    END IF;
    RETURN NULL;
END;
$$;

COMMENT ON FUNCTION access_fence_raise(uuid[]) IS 'Raises the access fence of each party for the running transaction: the next revision under the party''s row lock and the transaction''s id; in door mode raises it in the clinical database too, and otherwise notifies ferroehr_access_fence with an empty payload (#6851, #6983).';
COMMENT ON FUNCTION access_fence_noted() IS 'Raises the access fences of the parties the named columns of the changed row hold before and after the change, or the sentinel for a TRUNCATE or a key space change; a fence raised outside door mode notifies ferroehr_access_fence with an empty payload (#6851, #6983).';

REVOKE ALL ON FUNCTION access_fence_notify() FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION access_fence_notify() TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the access fence notification grant (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
