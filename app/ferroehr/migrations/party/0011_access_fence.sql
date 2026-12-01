-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the access fences (#6851, #6854).
--
-- A clinical commit is decided on the party copies as one read of the party
-- store confirmed them, and its guarded statement refuses when a party its
-- decision read the copies by has a fence the snapshot of that read did not
-- see. Every change of a binding row a copy is read by raises the fence of
-- each party the copies key the row by: the party's own row here, under that
-- row's lock alone, takes the next revision of that party and the changing
-- transaction's id. One party's changes queue on its row, so the newest
-- fence's transaction committed after every earlier one, and a snapshot that
-- sees it sees them all. Where the party domain shares the clinical
-- database, the same statement raises the fence there through
-- clinical_door.raise_fences; elsewhere the service copies the fences the
-- clinical database has not seen. The clinical database holds a keyed digest
-- of each party, never its id: the key lives here, so the clinical database
-- alone cannot reverse a digest.
--
-- No openEHR spec governs the copies or their fences: our own design.
--
-- Runs with search_path = party, ext, public.

-- The key of the fence digests, as HMAC-SHA256 (RFC 2104) takes it: the
-- 32-byte key and the key padded to the 64-byte block XORed with the inner
-- and outer pads, drawn from the operating system's random source by the
-- schema-preparation credential. The generation access_fence_mode names is
-- in force: the newest at the last epoch move.
CREATE TABLE access_fence_key (
    generation integer PRIMARY KEY CHECK (generation > 0),
    key        bytea NOT NULL CHECK (length(key) = 32),
    inner_pad  bytea NOT NULL CHECK (length(inner_pad) = 64),
    outer_pad  bytea NOT NULL CHECK (length(outer_pad) = 64),
    created_at timestamptz NOT NULL DEFAULT now()
);
COMMENT ON TABLE access_fence_key IS 'The HMAC-SHA256 key of the access fence digests; the generation access_fence_mode.key_generation names is in force. Read only by the party roles. Our own design (#6851).';

-- Whether this database's party changes raise their fences through
-- clinical_door.raise_fences, which the service sets at boot when the party
-- and clinical pools serve one database; otherwise the service copies them.
CREATE TABLE access_fence_mode (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    door      boolean NOT NULL DEFAULT false,
    epoch     bigint NOT NULL DEFAULT 0,
    epoch_order bigint NOT NULL DEFAULT 0,
    key_generation integer NOT NULL DEFAULT 0
);
INSERT INTO access_fence_mode (singleton) VALUES (true);
COMMENT ON TABLE access_fence_mode IS 'Whether party changes raise their access fences through clinical_door.raise_fences in their own transaction (one database) or leave them for the service to copy, and the fence epoch in force. Our own design (#6851).';
COMMENT ON COLUMN access_fence_mode.epoch IS 'The fence epoch: a digest of this store''s cluster, timeline, database and key generation, so a restored store or a new key starts fences no earlier fence row can shadow (#6851).';
COMMENT ON COLUMN access_fence_mode.epoch_order IS 'The order of the fence epoch: raised past the last one and the clock in microseconds at each move, so a fence of an earlier epoch never replaces one of a later epoch, even after a restore rewound this row (#6851).';
COMMENT ON COLUMN access_fence_mode.key_generation IS 'The key generation the digests use: the newest at the last epoch move, so a new key takes effect with the move that raises the sentinel; before the first move, the newest (#6851).';

-- The fence epoch of this store as it is now: its cluster's system
-- identifier, the timeline its WAL is written on, its database and the key
-- generation in force. A promoted standby writes WAL on a new timeline from
-- its promotion on, which the name of the WAL file holding the current
-- location carries in its first eight hex digits (PostgreSQL 19, "System
-- Administration Functions", pg_walfile_name and pg_current_wal_lsn, and
-- "WAL Internals"); the timeline pg_control_checkpoint reports moves only
-- at the next checkpoint.
CREATE FUNCTION access_fence_epoch() RETURNS bigint
    LANGUAGE sql VOLATILE SECURITY DEFINER
    SET search_path = pg_catalog, party
    RETURN hashtextextended(
        (SELECT s.system_identifier::text FROM pg_control_system() s) || ':'
        || substring(pg_walfile_name(pg_current_wal_lsn()), 1, 8) || ':'
        || (SELECT d.oid::text FROM pg_database d WHERE d.datname = current_database()) || ':'
        || coalesce((SELECT max(k.generation)::text FROM party.access_fence_key k), '0'),
        0);
COMMENT ON FUNCTION access_fence_epoch() IS 'The fence epoch of this store now: a digest of its system identifier, the timeline of its current WAL, its database and its key generation (#6851).';

-- Sets the mode from the database the clinical pool serves, as the service
-- read it at boot: the door only when it is this database; first it
-- refreshes the epoch above the clinical floor, so the table lock a move
-- takes comes before the mode row's, as in every move. The party roles may
-- not write the row otherwise.
CREATE FUNCTION access_fence_set_mode(clinical_system text, clinical_database text, clinical_floor bigint) RETURNS boolean
    LANGUAGE plpgsql VOLATILE SECURITY DEFINER
    SET search_path = pg_catalog, party
    AS $$
DECLARE
    door boolean;
BEGIN
    PERFORM party.access_fence_refresh_epoch(clinical_floor);
    UPDATE party.access_fence_mode
       SET door = (SELECT s.system_identifier::text = clinical_system
                          AND current_database()::text = clinical_database
                     FROM pg_control_system() s)
     WHERE singleton
    RETURNING new.door INTO door;
    RETURN door;
END;
$$;
COMMENT ON FUNCTION access_fence_set_mode(text, text, bigint) IS 'Refreshes the epoch above the clinical floor (access_fence_refresh_epoch), then sets access_fence_mode.door to whether the clinical pool, as the service read it at boot, serves this database; the only writer of the row besides the epoch refresh (#6851).';

-- The fence of each party: how many changes raised it, the transaction of
-- the newest, and the revision the clinical database holds. The nil UUID is
-- the sentinel, which every decision checks.
CREATE TABLE access_fence_party (
    party_id uuid PRIMARY KEY,
    revision bigint NOT NULL,
    xact     xid8 NOT NULL,
    copied   bigint NOT NULL DEFAULT 0
);
-- The fences the clinical database has not seen, which the service copies.
CREATE INDEX ix_access_fence_party_uncopied ON access_fence_party (party_id)
    WHERE copied < revision;
COMMENT ON TABLE access_fence_party IS 'The access fence of each party: its revision, the transaction that raised it last, and the revision the clinical database holds; the nil UUID is the sentinel. Our own design (#6851).';

-- The keyed digest of party under the key in force: HMAC-SHA256 over the
-- party's 16 bytes from the stored pads (RFC 2104 §2), truncated to its
-- leftmost 16 bytes (RFC 2104 §5), so no extension is needed. The nil UUID's
-- is 16 zero bytes, the sentinel. It carries no SET clause, so a statement
-- that calls it inlines it.
CREATE FUNCTION access_fence_digest(party uuid) RETURNS bytea
    LANGUAGE sql STABLE
    RETURN CASE WHEN party = '00000000-0000-0000-0000-000000000000'::uuid
                THEN '\x00000000000000000000000000000000'::bytea
                ELSE (SELECT pg_catalog.substring(pg_catalog.sha256(k.outer_pad
                                 OPERATOR(pg_catalog.||) pg_catalog.sha256(k.inner_pad
                                 OPERATOR(pg_catalog.||) pg_catalog.uuid_send(party))), 1, 16)
                        FROM party.access_fence_key k
                       ORDER BY k.generation = (SELECT m.key_generation FROM party.access_fence_mode m) DESC,
                                k.generation DESC
                       LIMIT 1) END;
COMMENT ON FUNCTION access_fence_digest(uuid) IS 'The HMAC-SHA256 digest, truncated to 16 bytes, of a party id under the access fence key in force (access_fence_mode.key_generation); 16 zero bytes for the sentinel. Our own design (#6851).';

-- Raises the fences of parties for the running transaction, and in door
-- mode raises them in the clinical database in the same transaction. A
-- missing key leaves a NULL digest, which the clinical key refuses, so the
-- change fails rather than its fence.
CREATE FUNCTION access_fence_raise(parties uuid[]) RETURNS void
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
    SELECT array_agg(access_fence_digest(r.party_id)), array_agg(r.revision), array_agg(r.xact)
      INTO keys, revisions, xacts
      FROM raised r WHERE r.door;
    IF keys IS NOT NULL THEN
        EXECUTE 'SELECT clinical_door.raise_fences($1, $2, $3, m.epoch, m.epoch_order) FROM party.access_fence_mode m'
          USING keys, revisions, xacts;
    END IF;
END;
$$;
COMMENT ON FUNCTION access_fence_raise(uuid[]) IS 'Raises the access fence of each party for the running transaction: the next revision under the party''s row lock and the transaction''s id; in door mode raises it in the clinical database too (#6851).';

-- Raises the fences of the parties the named columns of a changed row hold,
-- before and after the change; nothing once the transaction raised the
-- sentinel, which covers them. A TRUNCATE and a key space change raise the
-- sentinel.
CREATE FUNCTION access_fence_noted() RETURNS trigger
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
    SELECT array_agg(access_fence_digest(r.party_id)), array_agg(r.revision), array_agg(r.xact)
      INTO keys, revisions, xacts
      FROM raised r WHERE r.door;
    IF keys IS NOT NULL THEN
        EXECUTE 'SELECT clinical_door.raise_fences($1, $2, $3, m.epoch, m.epoch_order) FROM party.access_fence_mode m'
          USING keys, revisions, xacts;
    END IF;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION access_fence_noted() IS 'Raises the access fences of the parties the named columns of the changed row hold before and after the change, or the sentinel for a TRUNCATE or a key space change (#6851).';

-- Whether the stored epoch is not the one this store has now: after a
-- restore, a promotion or a new key.
CREATE FUNCTION access_fence_epoch_moved() RETURNS boolean
    LANGUAGE sql VOLATILE SECURITY DEFINER
    SET search_path = pg_catalog, party
    RETURN (SELECT m.epoch FROM party.access_fence_mode m) IS DISTINCT FROM party.access_fence_epoch();
COMMENT ON FUNCTION access_fence_epoch_moved() IS 'Whether access_fence_mode.epoch is not this store''s epoch now (#6851).';

-- Moves the stored epoch to the one this store has now, with the newest key
-- generation, and raises the sentinel, only when it moved; whether it moved.
-- The service calls it at boot, on the reconciler's cadence and before each
-- copy, so an ordinary restart refuses no decision in flight and a failover
-- under running replicas is caught within a round. The new order exceeds the
-- last one, the clock and the order of the clinical sentinel the service read
-- (clinical_floor), so no clock behind another host's leaves it below the
-- clinical rows; without a floor the move is refused. A move first waits out
-- every transaction that raised a fence and keeps new ones out until it
-- commits, for at most its lock_timeout, then the next round tries again.
CREATE FUNCTION access_fence_refresh_epoch(clinical_floor bigint) RETURNS boolean
    LANGUAGE plpgsql VOLATILE SECURITY DEFINER
    SET search_path = pg_catalog, party
    SET lock_timeout = '1s'
    AS $$
DECLARE
    moved boolean;
BEGIN
    IF NOT party.access_fence_epoch_moved() THEN
        RETURN false;
    END IF;
    IF clinical_floor IS NULL THEN
        RAISE EXCEPTION 'the access fence epoch moved, and no clinical floor was given to order the move'
            USING ERRCODE = 'invalid_parameter_value';
    END IF;
    LOCK TABLE party.access_fence_party IN SHARE ROW EXCLUSIVE MODE;
    UPDATE party.access_fence_mode
       SET epoch = party.access_fence_epoch(),
           key_generation = (SELECT coalesce(max(k.generation), 0) FROM party.access_fence_key k),
           epoch_order = greatest(epoch_order + 1,
                                  (extract(epoch FROM clock_timestamp()) * 1000000)::bigint,
                                  clinical_floor + 1)
     WHERE singleton AND epoch IS DISTINCT FROM party.access_fence_epoch()
    RETURNING true INTO moved;
    IF moved THEN
        PERFORM party.access_fence_raise(ARRAY['00000000-0000-0000-0000-000000000000'::uuid]);
    END IF;
    RETURN coalesce(moved, false);
END;
$$;
COMMENT ON FUNCTION access_fence_refresh_epoch(bigint) IS 'Moves access_fence_mode.epoch to this store''s epoch now, with the newest key and an order above the clinical floor, and raises the sentinel, only when it moved; whether it moved (#6851).';

-- The columns each binding table's copies are read by. A caller facts stamp
-- (binding_caller_fact_party) accompanies a change of the fact, record
-- subject or patient identifier rows, whose own triggers raise its fence.
CREATE TRIGGER binding_capability_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_capability
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('performer_id');
CREATE TRIGGER binding_client_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_client
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('party_id', 'provider_id');
CREATE TRIGGER binding_provider_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_provider
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('party_id');
CREATE TRIGGER binding_caller_fact_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_caller_fact
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('party_id', 'target_id');
CREATE TRIGGER binding_record_subject_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_record_subject
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('holder_id');
CREATE TRIGGER binding_patient_identifier_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_patient_identifier
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('holder_id');
CREATE TRIGGER binding_identifier_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_identifier
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('party_id');
CREATE TRIGGER binding_membership_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_membership
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('member_id', 'group_id');
CREATE TRIGGER binding_representation_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_representation
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('representative_id', 'subject_id');

CREATE TRIGGER binding_key_space_fenced AFTER INSERT OR DELETE ON binding_key_space
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted();
CREATE TRIGGER binding_key_space_state_fenced AFTER UPDATE OF state ON binding_key_space
    FOR EACH ROW WHEN (OLD.state IS DISTINCT FROM NEW.state) EXECUTE FUNCTION access_fence_noted();

DO $$
DECLARE
    t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['binding_capability', 'binding_client', 'binding_provider',
                             'binding_caller_fact', 'binding_record_subject', 'binding_patient_identifier',
                             'binding_identifier', 'binding_membership',
                             'binding_representation', 'binding_key_space'] LOOP
        EXECUTE format('CREATE TRIGGER %I AFTER TRUNCATE ON %I FOR EACH STATEMENT '
                       'EXECUTE FUNCTION access_fence_noted()', t || '_fenced_truncated', t);
    END LOOP;
END $$;

REVOKE ALL ON FUNCTION
    access_fence_epoch(),
    access_fence_epoch_moved(),
    access_fence_refresh_epoch(clinical_floor bigint),
    access_fence_digest(party uuid),
    access_fence_raise(parties uuid[]),
    access_fence_noted(),
    access_fence_set_mode(clinical_system text, clinical_database text, clinical_floor bigint)
    FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION
            access_fence_epoch_moved(),
            access_fence_refresh_epoch(clinical_floor bigint),
            access_fence_digest(party uuid),
            access_fence_raise(parties uuid[]),
            access_fence_set_mode(clinical_system text, clinical_database text, clinical_floor bigint)
            TO ferroehr_party;
        -- The mode is written only by access_fence_set_mode, and a key only by the
        -- schema-preparation credential.
        REVOKE INSERT, UPDATE, DELETE ON TABLE access_fence_mode FROM ferroehr_party;
        REVOKE INSERT, UPDATE, DELETE ON TABLE access_fence_key FROM ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the access fence grants (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
