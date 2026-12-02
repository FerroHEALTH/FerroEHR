-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a binding change no longer notifies at commit (#6972).
--
-- PostgreSQL delivers the notifications of different transactions in the
-- order the transactions committed (PostgreSQL 19, NOTIFY), so the commits
-- of transactions that notified wait on each other: measured on durable
-- commits, the one notification binding_stamped sent per binding commit
-- capped binding commits about different parties. Every decision already
-- rests on the stamps: a request takes a held lookup only when the newest
-- stamp lies below the xmin of the snapshot the copy holds or an exact read
-- of the stamps that snapshot did not see has dropped what they reach, and a
-- ride is judged by the same stamps after it ran (#5891, #6875). The
-- notification only dropped those lookups earlier, so the deferred trigger,
-- its function and the change set the statements gathered for it go. A
-- write of a PERSON's version still notifies ferroehr_party_binding with its
-- container (person_version_changed), which drops its name.
--
-- No openEHR spec governs the copies or their stamps: our own design.
--
-- Runs with search_path = party, ext, public.

DROP TRIGGER binding_stamped ON binding_stamp;
DROP FUNCTION binding_stamps_committed();

-- Each statement stamps what it changed, in one statement: the parties of
-- the rows, the key of each key row and the issuer of each other identifier
-- row. A statement trigger fires on a statement that changed no row
-- (PostgreSQL CREATE TRIGGER), so an empty transition table stamps nothing;
-- a key space, a TRUNCATE and a row trigger change what no row names, "*".
-- Each change is stamped once per statement, since ON CONFLICT DO UPDATE
-- cannot change one row twice in one command, and a stamp the transaction
-- already holds is left alone, its row lock held all the same (PostgreSQL
-- INSERT, ON CONFLICT DO UPDATE).
CREATE OR REPLACE FUNCTION binding_changed() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    IF TG_TABLE_NAME = 'binding_identifier' AND TG_OP = 'UPDATE' THEN
        INSERT INTO binding_stamp AS t (change, stamped_xid)
        SELECT DISTINCT v.x, pg_current_xact_id()
          FROM (SELECT * FROM changed UNION ALL SELECT * FROM gone) b,
               LATERAL (VALUES (jsonb_build_object('p', b.party_id)),
                   (CASE WHEN b.selector = 'key'
                         THEN jsonb_build_object('k', jsonb_build_array(
                                  b.issuer, b.identifier_type, b.value))
                         ELSE jsonb_build_object('g', b.issuer) END)) v (x)
        ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
         WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    ELSIF TG_TABLE_NAME = 'binding_identifier' AND TG_OP <> 'TRUNCATE' THEN
        INSERT INTO binding_stamp AS t (change, stamped_xid)
        SELECT DISTINCT v.x, pg_current_xact_id()
          FROM changed b,
               LATERAL (VALUES (jsonb_build_object('p', b.party_id)),
                   (CASE WHEN b.selector = 'key'
                         THEN jsonb_build_object('k', jsonb_build_array(
                                  b.issuer, b.identifier_type, b.value))
                         ELSE jsonb_build_object('g', b.issuer) END)) v (x)
        ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
         WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    ELSIF TG_TABLE_NAME = 'binding_membership' AND TG_OP = 'UPDATE' THEN
        INSERT INTO binding_stamp AS t (change, stamped_xid)
        SELECT DISTINCT jsonb_build_object('p', v.p), pg_current_xact_id()
          FROM (SELECT * FROM changed UNION ALL SELECT * FROM gone) b,
               LATERAL (VALUES (b.member_id), (b.group_id)) v (p)
        ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
         WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    ELSIF TG_TABLE_NAME = 'binding_membership' AND TG_OP <> 'TRUNCATE' THEN
        INSERT INTO binding_stamp AS t (change, stamped_xid)
        SELECT DISTINCT jsonb_build_object('p', v.p), pg_current_xact_id()
          FROM changed b, LATERAL (VALUES (b.member_id), (b.group_id)) v (p)
        ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
         WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    ELSIF TG_TABLE_NAME = 'binding_representation' AND TG_OP = 'UPDATE' THEN
        INSERT INTO binding_stamp AS t (change, stamped_xid)
        SELECT DISTINCT jsonb_build_object('p', v.p), pg_current_xact_id()
          FROM (SELECT * FROM changed UNION ALL SELECT * FROM gone) b,
               LATERAL (VALUES (b.representative_id), (b.subject_id)) v (p)
        ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
         WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    ELSIF TG_TABLE_NAME = 'binding_representation' AND TG_OP <> 'TRUNCATE' THEN
        INSERT INTO binding_stamp AS t (change, stamped_xid)
        SELECT DISTINCT jsonb_build_object('p', v.p), pg_current_xact_id()
          FROM changed b, LATERAL (VALUES (b.representative_id), (b.subject_id)) v (p)
        ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
         WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    ELSIF TG_LEVEL = 'STATEMENT' AND TG_OP <> 'TRUNCATE' THEN
        INSERT INTO binding_stamp AS t (change, stamped_xid)
        SELECT '"*"'::jsonb, pg_current_xact_id() WHERE EXISTS (SELECT FROM changed)
        ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
         WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    ELSE
        INSERT INTO binding_stamp AS t (change, stamped_xid)
        VALUES ('"*"'::jsonb, pg_current_xact_id())
        ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
         WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    END IF;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION binding_changed() IS
    'When the statement changed at least one binding row (its transition table changed is not empty, or it is a TRUNCATE or a row trigger), stamps each change it made in binding_stamp with the transaction''s id; a statement that changed no row stamps nothing (#6284, #6875, #6972).';

DROP FUNCTION binding_change_set(jsonb);
