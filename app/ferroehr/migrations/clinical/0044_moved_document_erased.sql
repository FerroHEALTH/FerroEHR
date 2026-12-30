-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the erasure of an EHR takes the content of a document that was moved
-- into it after an undone merge out of the record it was first written in (#8693,
-- GDPR Art. 17). That record keeps the place of each version as a deleted one,
-- whose audit says when its content was erased.
--
-- The erasure turns the decision on such a move from 'move' into 'leave', and that
-- change runs the function, so an erasure of several EHRs, the replay after a
-- restore and this migration all do the same.
--
-- No openEHR spec governs a physical deletion: our own design. A version without
-- content is a logically deleted one (RM common master06 §Logical Deletion).
--
-- Runs with search_path = clinical, ext, public.

CREATE FUNCTION moved_document_erased() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
DECLARE
    stands_in  text;
    -- The version that was copied, and the first one after it, the deletion of the move.
    last_moved integer;
    deletion   integer;
    contributions uuid[];
    -- The CONTRIBUTIONs that brought something else too, and the audits of that.
    kept       uuid[];
    kept_audits uuid[];
    audits     uuid[];
    part       record;
    told       jsonb := jsonb_build_object('_type', 'DV_TEXT', 'value',
        'The content of this document was erased on '
        || to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"') || '.');
BEGIN
    SELECT v.tier, v.sys_version INTO stands_in, last_moved
      FROM vo_head h JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id
     WHERE h.vo_id = OLD.vo_id AND v.ehr_id = OLD.ehr_id
       AND v.vo_id::text || '::' || v.creating_system_id || '::' || v.trunk_version::text
           || CASE WHEN v.branch_number = 0 THEN ''
                   ELSE '.' || v.branch_number::text || '.' || v.branch_version::text END
           = OLD.moved_from;
    IF last_moved IS NULL THEN
        RETURN NULL;
    END IF;
    PERFORM FROM version v WHERE v.tier = stands_in AND v.vo_id = OLD.vo_id
      ORDER BY v.sys_version FOR UPDATE;
    SELECT min(v.sys_version) INTO deletion FROM version v
     WHERE v.tier = stands_in AND v.vo_id = OLD.vo_id AND v.sys_version > last_moved
       AND v.lifecycle_state = '523';

    SELECT array_agg(DISTINCT o.id) INTO contributions FROM (
        SELECT v.contribution_id AS id FROM version v
         WHERE v.tier = stands_in AND v.vo_id = OLD.vo_id
           AND (v.sys_version <= last_moved OR v.sys_version = deletion)
        UNION ALL
        SELECT t.contribution_id FROM vo_attestation t
         WHERE t.tier = stands_in AND t.vo_id = OLD.vo_id AND t.sys_version <= last_moved) o;
    -- What else they brought into this record, by its documents: the cold tier has no
    -- index on the CONTRIBUTION. A document that was moved and erased the same way, in
    -- this statement or before it, is nothing else.
    SELECT array_agg(DISTINCT o.contribution_id),
           array_agg(DISTINCT o.commit_audit_id) FILTER (WHERE NOT o.attested)
      INTO kept, kept_audits
      FROM (SELECT v.contribution_id, v.commit_audit_id, v.tier, v.vo_id, v.sys_version,
                   false AS attested
              FROM vo_head h JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id
             WHERE h.ehr_id = OLD.ehr_id AND v.contribution_id = ANY (contributions)
            UNION ALL
            SELECT t.contribution_id, NULL, t.tier, t.vo_id, t.sys_version, true
              FROM vo_head h JOIN vo_attestation t ON t.tier = h.tier AND t.vo_id = h.vo_id
             WHERE h.ehr_id = OLD.ehr_id AND t.contribution_id = ANY (contributions)) o
     WHERE NOT EXISTS (
           SELECT FROM undone_merge_decision u
             JOIN version m ON m.tier = o.tier AND m.vo_id = o.vo_id
              AND m.vo_id::text || '::' || m.creating_system_id || '::' || m.trunk_version::text
                  || CASE WHEN m.branch_number = 0 THEN ''
                          ELSE '.' || m.branch_number::text || '.' || m.branch_version::text END
                  = u.moved_from
            WHERE u.ehr_id = OLD.ehr_id AND u.vo_id = o.vo_id AND u.decision = 'leave'
              AND (o.sys_version <= m.sys_version
                   OR (NOT o.attested AND o.sys_version = (
                       SELECT min(d.sys_version) FROM version d
                        WHERE d.tier = o.tier AND d.vo_id = o.vo_id
                          AND d.sys_version > m.sys_version AND d.lifecycle_state = '523'))));
    -- An audit that also stands for something else stays as it is: that of a
    -- CONTRIBUTION with another content, and the one an import has for all its versions,
    -- which the signatures of the others cover.
    SELECT array_agg(DISTINCT o.id) INTO audits FROM (
        SELECT v.commit_audit_id AS id FROM version v
         WHERE v.tier = stands_in AND v.vo_id = OLD.vo_id
           AND (v.sys_version <= last_moved OR v.sys_version = deletion)
        UNION ALL
        SELECT c.commit_audit_id FROM contribution c WHERE c.id = ANY (contributions)) o
     WHERE o.id <> ALL (coalesce(kept_audits, '{}'))
       AND NOT EXISTS (SELECT FROM contribution c
                        WHERE c.id = ANY (kept) AND c.commit_audit_id = o.id);

    DELETE FROM vo_attestation t
     WHERE t.tier = stands_in AND t.vo_id = OLD.vo_id AND t.sys_version <= last_moved;
    DELETE FROM blob_ref b
     WHERE b.tier = stands_in AND b.vo_id = OLD.vo_id AND b.sys_version <= last_moved;
    DELETE FROM version_notice q WHERE q.vo_id = OLD.vo_id AND q.sys_version <= last_moved;
    DELETE FROM item_tag g WHERE g.ehr_id = OLD.ehr_id AND g.target_vo_id = OLD.vo_id;
    -- Why it was held back from the person or restricted; that and when it was stays.
    UPDATE access_delay a SET note = NULL
     WHERE a.ehr_id = OLD.ehr_id AND a.vo_id = OLD.vo_id AND a.note IS NOT NULL;
    UPDATE restriction r SET note = NULL
     WHERE r.ehr_id = OLD.ehr_id AND r.vo_id = OLD.vo_id AND r.note IS NOT NULL;
    -- A version somebody committed here afterwards may hold the same content.
    DELETE FROM node n
     WHERE n.tier = stands_in AND n.vo_id = OLD.vo_id AND n.sys_version <= last_moved
       AND NOT EXISTS (SELECT FROM version v
                        WHERE v.tier = stands_in AND v.vo_id = OLD.vo_id
                          AND v.sys_version > last_moved AND v.content_key = n.sys_version
                          AND v.body IS NOT NULL);
    UPDATE version v
       SET lifecycle_state = '523', lifecycle_state_text = NULL, lifecycle_state_stated = NULL,
           body = NULL, content_digest = NULL, content_sys_version = NULL, template_id = NULL,
           signature = NULL, signature_client_supplied = false, wrapped_original = NULL,
           other_input_version_uids = NULL, origins = NULL
     WHERE v.tier = stands_in AND v.vo_id = OLD.vo_id
       AND (v.sys_version <= last_moved OR v.sys_version = deletion);
    DELETE FROM commit_audit_stated s WHERE s.id = ANY (audits);
    -- A committer can be the person or a relative, and up to v6.0.0-rc20 one that a
    -- sender stated lies in the part that audits share. Others may use that part, so
    -- these audits take the one of their system that names nobody, in the text whose
    -- digest a commit looks for (`SharedPart`).
    FOR part IN
        SELECT DISTINCT p.system_id, sha256(convert_to(format(
               '{"committer":null,"description":null,"system_id":%s}', to_json(p.system_id)),
               'UTF8')) AS digest
          FROM commit_audit_facts f JOIN commit_audit_shared p ON p.id = f.shared
         WHERE f.id = ANY (audits) ORDER BY digest
    LOOP
        INSERT INTO commit_audit_shared (digest, system_id)
        VALUES (part.digest, part.system_id) ON CONFLICT (digest) DO NOTHING;
        UPDATE commit_audit_facts f
           SET shared = (SELECT s.id FROM commit_audit_shared s WHERE s.digest = part.digest),
               description = told, attestation = NULL, change_type = '523',
               change_type_text = NULL,
               committer = '{"_type": "PARTY_IDENTIFIED", "name": "erased"}'
          FROM commit_audit_shared p
         WHERE f.id = ANY (audits) AND p.id = f.shared AND p.system_id = part.system_id;
    END LOOP;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION moved_document_erased() FROM PUBLIC;
COMMENT ON FUNCTION moved_document_erased() IS 'Empties the versions of a document that was moved into an EHR erased since, and the notes on it, in the record it was written in, and says so in their audits. Our own design (#8693).';

CREATE TRIGGER moved_document_erased AFTER UPDATE OF decision ON undone_merge_decision
    FOR EACH ROW
    WHEN (OLD.decision = 'move' AND OLD.done_at IS NOT NULL AND NEW.decision = 'leave')
    EXECUTE FUNCTION moved_document_erased();

-- The journal of withdrawals does not hold the note of a restriction, so a change of it
-- is no withdrawal: this file runs too while the journal cannot be written.
DROP TRIGGER restriction_withdrawn ON restriction;
CREATE TRIGGER restriction_withdrawn AFTER INSERT OR UPDATE OF lifted_at ON restriction
    FOR EACH ROW EXECUTE FUNCTION withdrawal_noted('ehr_id');

-- The erasure asks for the documents that went to its EHRs.
CREATE INDEX ix_undone_merge_decision_to_ehr ON undone_merge_decision (to_ehr_id)
    WHERE to_ehr_id IS NOT NULL;

-- The moves whose target was erased before this: the ones that still name it, and the
-- ones that were settled without it, which take the way of the others once more.
UPDATE undone_merge_decision u SET decision = 'move', to_ehr_id = u.ehr_id, moved_to = u.moved_from
 WHERE u.decision = 'leave' AND u.moved_from IS NOT NULL;
UPDATE undone_merge_decision u SET decision = 'leave', to_ehr_id = NULL, moved_to = NULL
 WHERE u.decision = 'move' AND u.done_at IS NOT NULL
   AND (u.to_ehr_id = u.ehr_id
        OR NOT EXISTS (SELECT FROM ehr e WHERE e.id = u.to_ehr_id));
