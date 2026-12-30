-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: an erased PERSON is named by no change stamp and by no row of the
-- identity feed (#8686, GDPR Art. 17).
--
-- The stamp of a login key held the key: its issuer, type and value. It holds
-- a number from 0 to 4095 now, which many keys share: a change of one drops
-- the held lookups of all that share its number, and the number does not tell
-- the key. A deleted key row stamps its party alone, since a lookup that met the
-- row rests on the party.
--
-- The register of the identity feed keeps the Registry's own id of a patient
-- whose PERSON was erased, with when, so the feed makes no PERSON for them
-- again. It keeps no identifier, no record subject and no PERSON of theirs.
--
-- A commit reads the head of its object before it writes, so one beside an
-- erasure could write the head of the erased party anew (#8691). A head that is
-- inserted for a later version than the first follows an earlier version, or it is
-- refused. A commit that updates a head runs none of this.
--
-- A commit of an older replica beside this file would leave a stamp in the old form,
-- so writes of the heads and the identifiers wait from the start. A commit writes the
-- head first. The identity feed holds its register and asks for a head next, so no
-- order is safe beside every write: the heads are locked with nothing else held, and
-- every later lock is waited for 150 ms, less than the one second of PostgreSQL's
-- deadlock_timeout. A refusal ends the attempt and gives the heads back, and the server
-- tries the file again (PostgreSQL 18, §13.3.4 Deadlocks).
--
-- No openEHR spec governs the stamps, the register or an erasure: our own design.
--
-- Runs with search_path = party, ext, public.

LOCK TABLE vo_head IN SHARE ROW EXCLUSIVE MODE;
SET LOCAL lock_timeout = '150ms';
LOCK TABLE binding_identifier IN SHARE ROW EXCLUSIVE MODE;

CREATE FUNCTION binding_key_number(p_issuer text, p_type text, p_value text) RETURNS integer
    LANGUAGE sql STABLE PARALLEL SAFE
    SET search_path = pg_catalog
BEGIN ATOMIC
    SELECT get_byte(d.digest, 0) * 16 + get_byte(d.digest, 1) / 16
      FROM (SELECT sha256(convert_to(p_issuer, 'UTF8') || '\x00'::bytea
                       || convert_to(p_type, 'UTF8') || '\x00'::bytea
                       || convert_to(p_value, 'UTF8')) AS digest) d;
END;
COMMENT ON FUNCTION binding_key_number(text, text, text) IS 'The number, 0 to 4095, the stamp of a login key holds in place of the key: the first twelve bits of the SHA-256 of its issuer, type and value with a zero byte between. Our own design (#8686).';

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
                         WHEN 'key' THEN jsonb_build_object('k', binding_key_number(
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
                         WHEN 'key' THEN CASE WHEN TG_OP <> 'DELETE' THEN jsonb_build_object('k',
                                  binding_key_number(b.issuer, b.identifier_type, b.value)) END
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
    'When the statement changed at least one binding row (its transition table changed is not empty, or it is a TRUNCATE or a row trigger), stamps each change it made in binding_stamp with the transaction''s id: the parties of the rows, the number of the key of a key row it did not delete and the issuer of a group_external_id row; a statement that changed no row stamps nothing (#6284, #6875, #6974, #8686).';

-- The stamps that hold a key go, and where one went, a stamp that names no row drops
-- every held lookup on every replica once. A store without one gets no row, which each
-- read that confirms the revisions would read.
WITH gone AS (DELETE FROM binding_stamp WHERE change ? 'k' RETURNING 1)
INSERT INTO binding_stamp AS t (change, stamped_xid)
    SELECT '"*"'::jsonb, pg_current_xact_id() WHERE EXISTS (SELECT FROM gone)
    ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid;
COMMENT ON COLUMN binding_stamp.change IS 'One change of a change set: {"p": party}, {"k": number of a login key}, {"g": issuer} or "*". Our own design.';

ALTER TABLE pmir_identity ADD COLUMN erased_at timestamptz;
COMMENT ON COLUMN pmir_identity.erased_at IS 'When the PERSON the identity was bound to was erased; the feed makes no PERSON for it again, and binds it to one somebody registers. Our own design (#8686).';

-- Called by the erasure before the binding rows of the PERSONs go, since they
-- say which identifiers and record subjects were theirs.
CREATE FUNCTION pmir_forget(p_persons uuid[]) RETURNS void
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
DECLARE
    known text[];
    naming text[];
BEGIN
    -- Their identities: the ones bound to them, and one bound to nobody that a
    -- waiting message gives a record subject of theirs. One it gives a mere
    -- identifier of theirs may be another patient, whose event goes and who is
    -- not marked.
    SELECT coalesce(array_agg(DISTINCT o.pix) FILTER (WHERE o.theirs), '{}'),
           coalesce(array_agg(DISTINCT o.pix), '{}')
      INTO known, naming FROM (
        SELECT i.pix_id AS pix, true AS theirs FROM pmir_identity i
         WHERE i.person_id = ANY (p_persons)
        UNION ALL
        SELECT e.event ->> 'id',
               EXISTS (SELECT FROM binding_record_subject b
                        WHERE b.holder_id = ANY (p_persons) AND b.namespace = s.stated ->> 'system'
                          AND lower(b.subject_id) = lower(s.stated ->> 'value'))
          FROM pmir_message m
               CROSS JOIN LATERAL jsonb_array_elements(m.events) e (event)
               CROSS JOIN LATERAL jsonb_array_elements(coalesce(e.event -> 'identifiers', '[]')
                                                    || coalesce(e.event -> 'pseudonyms', '[]')) s (stated)
         WHERE m.events IS NOT NULL
           AND NOT EXISTS (SELECT FROM pmir_identity i
                            WHERE i.pix_id = e.event ->> 'id' AND i.person_id IS NOT NULL)
           AND (EXISTS (SELECT FROM binding_patient_identifier b
                         WHERE b.holder_id = ANY (p_persons) AND b.issuer = s.stated ->> 'system'
                           AND b.value = s.stated ->> 'value')
                OR EXISTS (SELECT FROM binding_record_subject b
                            WHERE b.holder_id = ANY (p_persons) AND b.namespace = s.stated ->> 'system'
                              AND lower(b.subject_id) = lower(s.stated ->> 'value')))) o
     WHERE o.pix <> '';
    INSERT INTO pmir_identity AS i (pix_id, erased_at)
    SELECT k.pix, now() FROM unnest(known) k (pix)
        ON CONFLICT (pix_id) DO UPDATE
       SET person_id = NULL, erased_at = EXCLUDED.erased_at, updated_at = now();

    -- What a message that waits or was refused says of them; a retry asks the
    -- Registry again.
    UPDATE pmir_message m
       SET events = (SELECT coalesce(jsonb_agg(e.event ORDER BY e.at), '[]')
                       FROM jsonb_array_elements(m.events) WITH ORDINALITY e (event, at)
                      WHERE e.event ->> 'id' <> ALL (naming))
     WHERE m.events IS NOT NULL AND m.identities && naming;
    DELETE FROM pmir_suppression WHERE holder_id = ANY (p_persons);

    -- A merge keeps the record subjects another PERSON declares by now, which
    -- its undoing takes from there.
    UPDATE pmir_merge m
       SET subjects = (SELECT coalesce(jsonb_agg(s.subject ORDER BY s.at), '[]')
                         FROM jsonb_array_elements(m.subjects) WITH ORDINALITY s (subject, at)
                        WHERE EXISTS (SELECT FROM binding_record_subject b
                                       WHERE b.holder_id <> ALL (p_persons)
                                         AND b.namespace = s.subject ->> 0
                                         AND lower(b.subject_id) = lower(s.subject ->> 1))),
           survivor_subjects = CASE WHEN m.survivor_person = ANY (p_persons) THEN NULL
                                    ELSE m.survivor_subjects END,
           merged_person = CASE WHEN m.merged_person = ANY (p_persons) THEN NULL
                                ELSE m.merged_person END,
           survivor_person = CASE WHEN m.survivor_person = ANY (p_persons) THEN NULL
                                  ELSE m.survivor_person END
     WHERE m.merged_person = ANY (p_persons) OR m.survivor_person = ANY (p_persons)
        OR EXISTS (SELECT FROM jsonb_array_elements(m.subjects) s (subject)
                     JOIN binding_record_subject b ON b.namespace = s.subject ->> 0
                      AND lower(b.subject_id) = lower(s.subject ->> 1)
                    WHERE b.holder_id = ANY (p_persons));
END;
$$;
COMMENT ON FUNCTION pmir_forget(uuid[]) IS 'Takes the PERSONs out of the register of the identity feed and marks their identities erased. Our own design (#8686).';

-- PUBLIC holds EXECUTE by default, which would reach across the domains.
REVOKE ALL ON FUNCTION binding_key_number(text, text, text), pmir_forget(uuid[]) FROM PUBLIC;
DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION binding_key_number(text, text, text), pmir_forget(uuid[])
            TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the grants of the erased person (roles absent: see the role block NOTICE of ext)';
    END IF;
END $do$;

CREATE FUNCTION head_follows_a_version() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    IF NOT EXISTS (SELECT FROM version v
                    WHERE v.vo_id = NEW.vo_id AND v.sys_version < NEW.head_sys_version) THEN
        RAISE EXCEPTION 'the object of this version was erased beside its commit'
            USING ERRCODE = 'FE691';
    END IF;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION head_follows_a_version() FROM PUBLIC;
COMMENT ON FUNCTION head_follows_a_version() IS 'Refuses a later version of an object whose earlier versions are gone. Our own design (#8691).';
CREATE TRIGGER head_follows_a_version AFTER INSERT ON vo_head
    FOR EACH ROW WHEN (NEW.head_sys_version > 1)
    EXECUTE FUNCTION head_follows_a_version();

-- The PERSONs an earlier release erased.
SELECT pmir_forget(array_agg(DISTINCT p.person))
  FROM (SELECT person_id FROM pmir_identity UNION SELECT holder_id FROM pmir_suppression
        UNION SELECT merged_person FROM pmir_merge UNION SELECT survivor_person FROM pmir_merge) p (person)
 WHERE p.person IS NOT NULL AND NOT EXISTS (SELECT FROM vo_head h WHERE h.vo_id = p.person)
HAVING count(*) > 0;
