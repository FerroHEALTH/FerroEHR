-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the access fences (#6851, #6854).
--
-- A clinical commit is decided on the party copies at one read of the party
-- store's revisions, and its guarded statement refuses when a fence of a
-- party its decision read is above the fence revision of that read. Every
-- change of a binding row a copy is read by notes the parties the copies key
-- it by, and the transaction that made it takes the next fence revision at
-- its commit. Where the party domain shares the clinical database, the same
-- commit raises the fences through clinical_door.raise_fences; elsewhere the
-- noted parties wait here until the service copies them into the clinical
-- database, before the change answers. The clinical database holds a keyed
-- digest of each party, never its id: the key lives here, so the clinical
-- database alone cannot reverse a digest.
--
-- No openEHR spec governs the copies or their fences: our own design.
--
-- Runs with search_path = party, ext, public.

-- The committed counter a fence is raised to. It moves at the end of the
-- committing transaction, under the singleton's row lock, so a read that does
-- not see a change finds a lower value than the change takes.
ALTER TABLE binding_grant_revision ADD COLUMN fence_revision bigint NOT NULL DEFAULT 0;
COMMENT ON COLUMN binding_grant_revision.fence_revision IS 'The revision of the access fences, which moves once at the commit of each transaction that changed a binding row a copy is read by (#6851).';

-- The key of the fence digests, as HMAC-SHA256 (RFC 2104) takes it: the
-- 32-byte key and the key padded to the 64-byte block XORed with the inner
-- and outer pads, written once by the service from the operating system's
-- random source. The newest generation is in force.
CREATE TABLE access_fence_key (
    generation integer PRIMARY KEY CHECK (generation > 0),
    key        bytea NOT NULL CHECK (length(key) = 32),
    inner_pad  bytea NOT NULL CHECK (length(inner_pad) = 64),
    outer_pad  bytea NOT NULL CHECK (length(outer_pad) = 64),
    created_at timestamptz NOT NULL DEFAULT now()
);
COMMENT ON TABLE access_fence_key IS 'The HMAC-SHA256 key of the access fence digests; the newest generation is in force. Read only by the party roles. Our own design (#6851).';

-- Whether this database's party commits raise their fences through
-- clinical_door.raise_fences, which the service sets at boot when the party
-- and clinical pools serve one database; otherwise they wait in
-- access_fence_pending for the service to copy them.
CREATE TABLE access_fence_mode (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    door      boolean NOT NULL DEFAULT false
);
INSERT INTO access_fence_mode (singleton) VALUES (true);
COMMENT ON TABLE access_fence_mode IS 'Whether party commits raise their access fences through clinical_door.raise_fences in their own transaction (one database) or leave them for the service to copy. Our own design (#6851).';

-- Sets the mode from the database the clinical pool serves, as the service
-- read it there at boot: the door only when it is this database. The party
-- roles may not write the row otherwise.
CREATE FUNCTION access_fence_set_mode(clinical_system text, clinical_database text) RETURNS boolean
    LANGUAGE sql VOLATILE SECURITY DEFINER
    SET search_path = party, pg_catalog
    BEGIN ATOMIC
        UPDATE party.access_fence_mode
           SET door = (SELECT s.system_identifier::text = clinical_system
                              AND current_database()::text = clinical_database
                         FROM pg_control_system() s)
         WHERE singleton
        RETURNING door;
    END;
COMMENT ON FUNCTION access_fence_set_mode(text, text) IS 'Sets access_fence_mode.door to whether the clinical pool, as the service read it at boot, serves this database; the only writer of the row (#6851).';

-- The parties whose fences a transaction raises, by transaction; revision is
-- set at its commit. The nil UUID is the sentinel, which every decision
-- checks.
CREATE TABLE access_fence_pending (
    party_id uuid NOT NULL,
    xact     xid8 NOT NULL,
    revision bigint,
    PRIMARY KEY (party_id, xact)
);
CREATE INDEX ix_access_fence_pending_xact ON access_fence_pending (xact);
COMMENT ON TABLE access_fence_pending IS 'The parties whose access fences a committed transaction raised and the service has not yet copied into the clinical database; the nil UUID is the sentinel. Our own design (#6851).';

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
                        FROM party.access_fence_key k ORDER BY k.generation DESC LIMIT 1) END;
COMMENT ON FUNCTION access_fence_digest(uuid) IS 'The HMAC-SHA256 digest, truncated to 16 bytes, of a party id under the access fence key in force; 16 zero bytes for the sentinel. Our own design (#6851).';

-- Notes, for the running transaction, the parties the named columns of a
-- changed row hold, before and after the change; nothing once the
-- transaction noted the sentinel, which covers them. A TRUNCATE and a key
-- space change note the sentinel.
CREATE FUNCTION access_fence_noted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    IF current_setting('ferroehr.fence_everyone', true) IS NOT DISTINCT FROM pg_current_xact_id()::text THEN
        RETURN NULL;
    END IF;
    IF TG_OP = 'TRUNCATE' OR TG_TABLE_NAME = 'binding_key_space' THEN
        INSERT INTO access_fence_pending (party_id, xact)
        VALUES ('00000000-0000-0000-0000-000000000000', pg_current_xact_id())
        ON CONFLICT DO NOTHING;
        PERFORM set_config('ferroehr.fence_everyone', pg_current_xact_id()::text, true);
        RETURN NULL;
    END IF;
    INSERT INTO access_fence_pending (party_id, xact)
    SELECT DISTINCT (r ->> c)::uuid, pg_current_xact_id()
      FROM unnest(TG_ARGV) c,
           LATERAL (VALUES (to_jsonb(OLD)), (to_jsonb(NEW))) v (r)
     WHERE r ->> c IS NOT NULL
    ON CONFLICT DO NOTHING;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION access_fence_noted() IS 'Notes, for the running transaction, the parties the named columns of the changed row hold before and after the change, or the sentinel for a TRUNCATE or a key space change (#6851).';

-- At the commit of a transaction that noted parties, once: the next fence
-- revision, and where the mode says so the fences raised through
-- clinical_door.raise_fences in the same transaction and the rows gone;
-- otherwise the revision set on the rows the service copies.
CREATE FUNCTION access_fence_committed() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
DECLARE
    revised bigint;
BEGIN
    IF current_setting('ferroehr.fence_revised', true) IS NOT DISTINCT FROM pg_current_xact_id()::text THEN
        RETURN NULL;
    END IF;
    PERFORM set_config('ferroehr.fence_revised', pg_current_xact_id()::text, true);
    UPDATE binding_grant_revision SET fence_revision = fence_revision + 1
     WHERE singleton RETURNING fence_revision INTO revised;
    IF (SELECT m.door FROM access_fence_mode m) THEN
        EXECUTE 'SELECT clinical_door.raise_fences(ARRAY(SELECT party.access_fence_digest(p.party_id) '
                'FROM party.access_fence_pending p WHERE p.xact = pg_current_xact_id()), $1)'
          USING revised;
        DELETE FROM access_fence_pending WHERE xact = pg_current_xact_id();
    ELSE
        UPDATE access_fence_pending SET revision = revised WHERE xact = pg_current_xact_id();
    END IF;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION access_fence_committed() IS 'At the commit of a transaction that noted parties, moves fence_revision once; in door mode raises their fences through clinical_door.raise_fences and drops the rows, otherwise sets the revision on them for the service to copy (#6851).';

CREATE CONSTRAINT TRIGGER access_fence_pending_committed
    AFTER INSERT ON access_fence_pending DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION access_fence_committed();

-- The columns each binding table's copies are read by.
CREATE TRIGGER binding_capability_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_capability
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('performer_id');
CREATE TRIGGER binding_client_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_client
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('party_id', 'provider_id');
CREATE TRIGGER binding_provider_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_provider
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('party_id');
CREATE TRIGGER binding_caller_fact_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_caller_fact
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('party_id', 'target_id');
CREATE TRIGGER binding_caller_fact_party_fenced AFTER INSERT OR UPDATE OR DELETE ON binding_caller_fact_party
    FOR EACH ROW EXECUTE FUNCTION access_fence_noted('party_id');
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
                             'binding_caller_fact', 'binding_caller_fact_party',
                             'binding_record_subject', 'binding_patient_identifier',
                             'binding_identifier', 'binding_membership',
                             'binding_representation', 'binding_key_space'] LOOP
        EXECUTE format('CREATE TRIGGER %I AFTER TRUNCATE ON %I FOR EACH STATEMENT '
                       'EXECUTE FUNCTION access_fence_noted()', t || '_fenced_truncated', t);
    END LOOP;
END $$;

REVOKE ALL ON FUNCTION
    access_fence_digest(party uuid),
    access_fence_noted(),
    access_fence_committed(),
    access_fence_set_mode(clinical_system text, clinical_database text)
    FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION
            access_fence_digest(party uuid),
            access_fence_set_mode(clinical_system text, clinical_database text)
            TO ferroehr_party;
        -- The mode is written only by access_fence_set_mode, and a key is never changed.
        REVOKE INSERT, UPDATE, DELETE ON TABLE access_fence_mode FROM ferroehr_party;
        REVOKE UPDATE, DELETE ON TABLE access_fence_key FROM ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the access fence grants (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
