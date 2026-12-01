-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the per-key stamps of the binding side table (#6875).
--
-- A transaction that changes a key row, a membership, a representation or a
-- key space's state stamps each change of its change set (a party, a login
-- key, a group issuer, or "*" for a change no row names) with its
-- transaction id, one row per change, where it moved one revision row
-- before. Commits about different parties write different rows, so they no
-- longer queue on one row lock. A replica's lookup copy holds the snapshot it
-- was confirmed at and reads, in the request's one read of the store's
-- revisions, the stamps that snapshot did not see: stamped_xid >=
-- pg_snapshot_xmin(held) AND NOT pg_visible_in_snapshot(stamped_xid, held)
-- (PostgreSQL 19, "Transaction ID and Snapshot Information Functions"). A
-- stamp is overwritten only by a transaction that waited for the row lock of
-- the one before it, so a stamp a snapshot did not see is never hidden by a
-- later one it did see. The notification at commit stays as a proactive drop.
--
-- No openEHR spec governs the copies or their stamps: our own design.
--
-- Runs with search_path = party, ext, public.

-- ── binding_stamp ───────────────────────────────────────────────────────────
CREATE TABLE binding_stamp (
    -- One change of a change set: {"p": party}, {"k": [issuer, type, value]},
    -- {"g": issuer} or "*".
    change      jsonb PRIMARY KEY,
    stamped_xid xid8 NOT NULL
);
CREATE INDEX ix_binding_stamp_stamped ON binding_stamp (stamped_xid);
COMMENT ON TABLE binding_stamp IS 'The transaction that last changed the binding side table rows each change names: a party, a login key, a group issuer, or "*". Our own design (#6875).';
COMMENT ON COLUMN binding_stamp.stamped_xid IS 'pg_current_xact_id() of the transaction that last stamped the change.';

-- Each statement stamps what it changed and adds it to the transaction's
-- change set, in one statement: the parties of the rows, the key of each key
-- row and the issuer of each other identifier row. A statement trigger fires
-- on a statement that changed no row (PostgreSQL CREATE TRIGGER), so an empty
-- change set stamps nothing; a key space, a TRUNCATE and a row trigger change
-- what no row names, "*". A stamp the transaction already holds is left
-- alone; its row lock is held all the same (PostgreSQL INSERT, ON CONFLICT
-- DO UPDATE).
CREATE OR REPLACE FUNCTION binding_changed() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
DECLARE
    noted text;
BEGIN
    IF TG_TABLE_NAME = 'binding_identifier' AND TG_OP = 'UPDATE' THEN
        WITH s AS (SELECT jsonb_agg(DISTINCT x) AS items
                     FROM (SELECT * FROM changed UNION ALL SELECT * FROM gone) b,
                          LATERAL (VALUES (jsonb_build_object('p', b.party_id)),
                              (CASE WHEN b.selector = 'key'
                                    THEN jsonb_build_object('k', jsonb_build_array(
                                             b.issuer, b.identifier_type, b.value))
                                    ELSE jsonb_build_object('g', b.issuer) END)) v (x)),
             t AS (INSERT INTO binding_stamp AS t (change, stamped_xid)
                   SELECT e, pg_current_xact_id() FROM s, jsonb_array_elements(s.items) e
                   ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
                    WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid)
        SELECT set_config('ferroehr.binding_changes', binding_change_set(s.items), true)
          INTO noted FROM s WHERE s.items IS NOT NULL;
    ELSIF TG_TABLE_NAME = 'binding_identifier' AND TG_OP <> 'TRUNCATE' THEN
        WITH s AS (SELECT jsonb_agg(DISTINCT x) AS items
                     FROM changed b,
                          LATERAL (VALUES (jsonb_build_object('p', b.party_id)),
                              (CASE WHEN b.selector = 'key'
                                    THEN jsonb_build_object('k', jsonb_build_array(
                                             b.issuer, b.identifier_type, b.value))
                                    ELSE jsonb_build_object('g', b.issuer) END)) v (x)),
             t AS (INSERT INTO binding_stamp AS t (change, stamped_xid)
                   SELECT e, pg_current_xact_id() FROM s, jsonb_array_elements(s.items) e
                   ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
                    WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid)
        SELECT set_config('ferroehr.binding_changes', binding_change_set(s.items), true)
          INTO noted FROM s WHERE s.items IS NOT NULL;
    ELSIF TG_TABLE_NAME = 'binding_membership' AND TG_OP = 'UPDATE' THEN
        WITH s AS (SELECT jsonb_agg(DISTINCT jsonb_build_object('p', p)) AS items
                     FROM (SELECT * FROM changed UNION ALL SELECT * FROM gone) b,
                          LATERAL (VALUES (b.member_id), (b.group_id)) v (p)),
             t AS (INSERT INTO binding_stamp AS t (change, stamped_xid)
                   SELECT e, pg_current_xact_id() FROM s, jsonb_array_elements(s.items) e
                   ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
                    WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid)
        SELECT set_config('ferroehr.binding_changes', binding_change_set(s.items), true)
          INTO noted FROM s WHERE s.items IS NOT NULL;
    ELSIF TG_TABLE_NAME = 'binding_membership' AND TG_OP <> 'TRUNCATE' THEN
        WITH s AS (SELECT jsonb_agg(DISTINCT jsonb_build_object('p', p)) AS items
                     FROM changed b, LATERAL (VALUES (b.member_id), (b.group_id)) v (p)),
             t AS (INSERT INTO binding_stamp AS t (change, stamped_xid)
                   SELECT e, pg_current_xact_id() FROM s, jsonb_array_elements(s.items) e
                   ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
                    WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid)
        SELECT set_config('ferroehr.binding_changes', binding_change_set(s.items), true)
          INTO noted FROM s WHERE s.items IS NOT NULL;
    ELSIF TG_TABLE_NAME = 'binding_representation' AND TG_OP = 'UPDATE' THEN
        WITH s AS (SELECT jsonb_agg(DISTINCT jsonb_build_object('p', p)) AS items
                     FROM (SELECT * FROM changed UNION ALL SELECT * FROM gone) b,
                          LATERAL (VALUES (b.representative_id), (b.subject_id)) v (p)),
             t AS (INSERT INTO binding_stamp AS t (change, stamped_xid)
                   SELECT e, pg_current_xact_id() FROM s, jsonb_array_elements(s.items) e
                   ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
                    WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid)
        SELECT set_config('ferroehr.binding_changes', binding_change_set(s.items), true)
          INTO noted FROM s WHERE s.items IS NOT NULL;
    ELSIF TG_TABLE_NAME = 'binding_representation' AND TG_OP <> 'TRUNCATE' THEN
        WITH s AS (SELECT jsonb_agg(DISTINCT jsonb_build_object('p', p)) AS items
                     FROM changed b,
                          LATERAL (VALUES (b.representative_id), (b.subject_id)) v (p)),
             t AS (INSERT INTO binding_stamp AS t (change, stamped_xid)
                   SELECT e, pg_current_xact_id() FROM s, jsonb_array_elements(s.items) e
                   ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
                    WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid)
        SELECT set_config('ferroehr.binding_changes', binding_change_set(s.items), true)
          INTO noted FROM s WHERE s.items IS NOT NULL;
    ELSIF TG_LEVEL = 'STATEMENT' AND TG_OP <> 'TRUNCATE' THEN
        WITH t AS (INSERT INTO binding_stamp AS t (change, stamped_xid)
                   SELECT '"*"'::jsonb, pg_current_xact_id() WHERE EXISTS (SELECT FROM changed)
                   ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
                    WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid)
        SELECT set_config('ferroehr.binding_changes', '["*"]', true)
          INTO noted WHERE EXISTS (SELECT FROM changed);
    ELSE
        WITH t AS (INSERT INTO binding_stamp AS t (change, stamped_xid)
                   VALUES ('"*"'::jsonb, pg_current_xact_id())
                   ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
                    WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid)
        SELECT set_config('ferroehr.binding_changes', '["*"]', true) INTO noted;
    END IF;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION binding_changed() IS
    'When the statement changed at least one binding row (its transition table changed is not empty, or it is a TRUNCATE or a row trigger), stamps each change it made in binding_stamp with the transaction''s id and adds it to the transaction''s change set; a statement that changed no row stamps nothing (#6284, #6403, #6875).';

-- Notifies ferroehr_party_binding once per transaction, at its commit, with
-- its change set, from the first stamp row the transaction wrote: a deferred
-- constraint trigger fires at the end of the transaction (PostgreSQL CREATE
-- TRIGGER), and a notification is delivered only once the transaction
-- commits (PostgreSQL NOTIFY).
CREATE FUNCTION binding_stamps_committed() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    IF current_setting('ferroehr.binding_notified', true) IS NOT DISTINCT FROM pg_current_xact_id()::text THEN
        RETURN NULL;
    END IF;
    -- NOTE: PostgreSQL NOTIFY, a payload is shorter than 8000 bytes; a longer change set is "*".
    PERFORM set_config('ferroehr.binding_notified', pg_current_xact_id()::text, true),
            pg_notify('ferroehr_party_binding', CASE WHEN length(n.payload) < 7900
                      THEN n.payload ELSE '{"c": ["*"]}' END)
      FROM (SELECT jsonb_build_object('c', coalesce(nullif(
                       current_setting('ferroehr.binding_changes', true), ''), '["*"]')::jsonb)::text
                   AS payload) n;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION binding_stamps_committed() IS
    'Notifies ferroehr_party_binding at commit, once in the transaction, with its change set (binding_changed), so each replica drops the lookups the change set names before its next confirming read (#6403, #6875).';
CREATE CONSTRAINT TRIGGER binding_stamped
    AFTER INSERT OR UPDATE ON binding_stamp DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION binding_stamps_committed();

-- Whether a stamp exists that the snapshot held did not see. The xmin bound
-- and the ordered LIMIT keep it a backward range scan of
-- ix_binding_stamp_stamped, as party.facts_behind (#6635). A copy never
-- confirmed (NULL) is behind.
CREATE FUNCTION binding_behind(held pg_snapshot) RETURNS boolean
    LANGUAGE sql STABLE PARALLEL SAFE
BEGIN ATOMIC
    SELECT held IS NULL OR (
        SELECT s.stamped_xid FROM binding_stamp s
         WHERE s.stamped_xid >= pg_snapshot_xmin(held)
           AND NOT pg_visible_in_snapshot(s.stamped_xid, held)
         ORDER BY s.stamped_xid DESC
         LIMIT 1) IS NOT NULL;
END;
COMMENT ON FUNCTION binding_behind(pg_snapshot) IS 'Whether binding_stamp holds a stamp the snapshot held did not see, so a lookup copy confirmed at it is behind. Our own design (#6875).';

-- The changes stamped by transactions the snapshot held did not see: NULL
-- when there are none, and "*" for a copy never confirmed (NULL) or for more
-- than 256 changes, which drop every lookup.
CREATE FUNCTION binding_changes(held pg_snapshot) RETURNS jsonb
    LANGUAGE sql STABLE PARALLEL SAFE
BEGIN ATOMIC
    SELECT CASE WHEN held IS NULL THEN '["*"]'::jsonb
                WHEN count(*) > 256 THEN '["*"]'::jsonb
                ELSE jsonb_agg(u.change) END
      FROM (SELECT s.change FROM binding_stamp s
             WHERE s.stamped_xid >= pg_snapshot_xmin(held)
               AND NOT pg_visible_in_snapshot(s.stamped_xid, held)
             ORDER BY s.stamped_xid DESC
             LIMIT 257) u;
END;
COMMENT ON FUNCTION binding_changes(pg_snapshot) IS 'The changes binding_stamp holds that the snapshot held did not see; NULL when none, "*" for no snapshot or more than 256 changes. Our own design (#6875).';

-- The door reads the binding stamps against the snapshot the lookup copy
-- holds beside the caller facts against the facts copy's: held[1] is the
-- facts copy's snapshot, held[2] the lookup copy's (#6320, #6875). It returns
-- two flags and a counter that carry no personal data.
DROP FUNCTION IF EXISTS party_door.party_revisions(pg_snapshot);
CREATE OR REPLACE FUNCTION party_door.party_revisions(held pg_snapshot[])
RETURNS TABLE (grants bigint, facts_behind boolean, bindings_behind boolean)
LANGUAGE sql STABLE SECURITY DEFINER
SET search_path = party, pg_catalog
AS $$
    SELECT r.revision, party.facts_behind(held[1]), party.binding_behind(held[2])
    FROM party.binding_grant_revision r
$$;
COMMENT ON FUNCTION party_door.party_revisions(pg_snapshot[]) IS 'The party store''s grant revision and whether a caller facts stamp or a binding stamp exists that the snapshots held (the facts copy''s, then the lookup copy''s) did not see, the only party facts a clinical statement reads. Our own design (#6320, #6074, #6875).';
REVOKE ALL ON FUNCTION party_door.party_revisions(pg_snapshot[]) FROM PUBLIC;

DROP TRIGGER binding_revision_moved ON binding_grant_revision;
DROP FUNCTION binding_revision_committed();
ALTER TABLE binding_grant_revision DROP COLUMN binding_revision;
COMMENT ON TABLE binding_grant_revision IS 'The revision of binding_client and binding_capability, which moves with each change of either. Our own design.';

REVOKE ALL ON FUNCTION
    binding_stamps_committed(),
    binding_behind(held pg_snapshot),
    binding_changes(held pg_snapshot)
    FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION
            binding_behind(held pg_snapshot),
            binding_changes(held pg_snapshot)
            TO ferroehr_party, ferroehr_party_reader;
        GRANT EXECUTE ON FUNCTION party_door.party_revisions(held pg_snapshot[])
            TO ferroehr_party, ferroehr_party_reader;
        IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
            GRANT EXECUTE ON FUNCTION party_door.party_revisions(held pg_snapshot[])
                TO ferroehr_clinical, ferroehr_clinical_reader;
        END IF;
    ELSE
        RAISE NOTICE 'skipping the binding stamp grants (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
