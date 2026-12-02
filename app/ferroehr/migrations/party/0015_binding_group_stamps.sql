-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a group issuer is stamped only by a row the binding lookup reads
-- (#6974).
--
-- The lookup reads the key rows of a login and, under a group issuer, the
-- group_external_id rows of the groups its parties belong to
-- (party_binding::lookup). A change of a user_name, external_id or
-- group_display_name row reaches neither, so it stamps the party of the row
-- and no group issuer: SCIM user commits under one issuer no longer write the
-- same stamp row, and no lookup is dropped for a row it never read. A key row
-- stamps its key and a group_external_id row its issuer, as before.
--
-- No openEHR spec governs the change set: our own design.
--
-- Runs with search_path = party, ext, public.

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
                   (CASE b.selector
                         WHEN 'key' THEN jsonb_build_object('k', jsonb_build_array(
                                  b.issuer, b.identifier_type, b.value))
                         WHEN 'group_external_id' THEN jsonb_build_object('g', b.issuer)
                    END)) v (x)
         WHERE v.x IS NOT NULL
        ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
         WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    ELSIF TG_TABLE_NAME = 'binding_identifier' AND TG_OP <> 'TRUNCATE' THEN
        INSERT INTO binding_stamp AS t (change, stamped_xid)
        SELECT DISTINCT v.x, pg_current_xact_id()
          FROM changed b,
               LATERAL (VALUES (jsonb_build_object('p', b.party_id)),
                   (CASE b.selector
                         WHEN 'key' THEN jsonb_build_object('k', jsonb_build_array(
                                  b.issuer, b.identifier_type, b.value))
                         WHEN 'group_external_id' THEN jsonb_build_object('g', b.issuer)
                    END)) v (x)
         WHERE v.x IS NOT NULL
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
    'When the statement changed at least one binding row (its transition table changed is not empty, or it is a TRUNCATE or a row trigger), stamps each change it made in binding_stamp with the transaction''s id: the parties of the rows, the key of a key row and the issuer of a group_external_id row; a statement that changed no row stamps nothing (#6284, #6875, #6974).';
