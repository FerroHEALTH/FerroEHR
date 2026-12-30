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
    -- The version that was copied, and the first one after it, the deletion of the move.
    last_moved integer;
    deletion   integer;
    contributions uuid[];
    audits     uuid[];
    told       jsonb := jsonb_build_object('_type', 'DV_TEXT', 'value',
        'The content of this document was erased on '
        || to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"') || '.');
BEGIN
    SELECT v.sys_version INTO last_moved FROM version v
     WHERE v.vo_id = OLD.vo_id AND v.ehr_id = OLD.ehr_id
       AND v.vo_id::text || '::' || v.creating_system_id || '::' || v.trunk_version::text
           || CASE WHEN v.branch_number = 0 THEN ''
                   ELSE '.' || v.branch_number::text || '.' || v.branch_version::text END
           = OLD.moved_from;
    IF last_moved IS NULL THEN
        RETURN NULL;
    END IF;
    PERFORM FROM version v WHERE v.vo_id = OLD.vo_id ORDER BY v.sys_version FOR UPDATE;
    SELECT min(v.sys_version) INTO deletion FROM version v
     WHERE v.vo_id = OLD.vo_id AND v.sys_version > last_moved AND v.lifecycle_state = '523';

    SELECT array_agg(DISTINCT o.id) INTO contributions FROM (
        SELECT v.contribution_id AS id FROM version v
         WHERE v.vo_id = OLD.vo_id AND (v.sys_version <= last_moved OR v.sys_version = deletion)
        UNION ALL
        SELECT t.contribution_id FROM vo_attestation t
         WHERE t.vo_id = OLD.vo_id AND t.sys_version <= last_moved) o;
    -- An audit that also stands for something else stays as it is: that of a
    -- CONTRIBUTION with another content, and the one an import has for all its versions,
    -- which the signatures of the others cover.
    SELECT array_agg(DISTINCT o.id) INTO audits FROM (
        SELECT v.commit_audit_id AS id, v.contribution_id AS contribution FROM version v
         WHERE v.vo_id = OLD.vo_id AND (v.sys_version <= last_moved OR v.sys_version = deletion)
        UNION ALL
        SELECT c.commit_audit_id, c.id FROM contribution c WHERE c.id = ANY (contributions)) o
     WHERE NOT EXISTS (SELECT FROM version v
                        WHERE v.contribution_id = o.contribution AND v.commit_audit_id = o.id
                          AND NOT (v.vo_id = OLD.vo_id
                                   AND (v.sys_version <= last_moved OR v.sys_version = deletion)))
       AND NOT EXISTS (SELECT FROM contribution c
                        WHERE c.commit_audit_id = o.id
                          AND (EXISTS (SELECT FROM version v WHERE v.contribution_id = c.id
                                          AND NOT (v.vo_id = OLD.vo_id AND (v.sys_version <= last_moved
                                                                            OR v.sys_version = deletion)))
                               OR EXISTS (SELECT FROM vo_attestation t WHERE t.contribution_id = c.id
                                             AND NOT (t.vo_id = OLD.vo_id
                                                      AND t.sys_version <= last_moved))));

    DELETE FROM vo_attestation t WHERE t.vo_id = OLD.vo_id AND t.sys_version <= last_moved;
    DELETE FROM blob_ref b WHERE b.vo_id = OLD.vo_id AND b.sys_version <= last_moved;
    DELETE FROM version_notice q WHERE q.vo_id = OLD.vo_id AND q.sys_version <= last_moved;
    DELETE FROM item_tag g WHERE g.target_vo_id = OLD.vo_id;
    -- A version somebody committed here afterwards may hold the same content.
    DELETE FROM node n WHERE n.vo_id = OLD.vo_id AND n.sys_version <= last_moved
       AND NOT EXISTS (SELECT FROM version v WHERE v.vo_id = OLD.vo_id
                          AND v.sys_version > last_moved AND v.content_key = n.sys_version
                          AND v.body IS NOT NULL);
    UPDATE version v
       SET lifecycle_state = '523', lifecycle_state_text = NULL, lifecycle_state_stated = NULL,
           body = NULL, content_digest = NULL, content_sys_version = NULL, template_id = NULL,
           signature = NULL, signature_client_supplied = false, wrapped_original = NULL,
           other_input_version_uids = NULL, origins = NULL
     WHERE v.vo_id = OLD.vo_id AND (v.sys_version <= last_moved OR v.sys_version = deletion);
    DELETE FROM commit_audit_stated s WHERE s.id = ANY (audits);
    -- A committer on the audit's own row can be the person or a relative.
    UPDATE commit_audit_facts f
       SET description = told, attestation = NULL, change_type = '523', change_type_text = NULL,
           committer = CASE WHEN f.committer IS NOT NULL THEN
               '{"_type": "PARTY_IDENTIFIED", "name": "erased"}'::jsonb END
     WHERE f.id = ANY (audits);
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION moved_document_erased() FROM PUBLIC;
COMMENT ON FUNCTION moved_document_erased() IS 'Empties the versions of a document that was moved into an EHR erased since, in the record it was written in, and says so in their audits. Our own design (#8693).';

CREATE TRIGGER moved_document_erased AFTER UPDATE OF decision ON undone_merge_decision
    FOR EACH ROW
    WHEN (OLD.decision = 'move' AND OLD.done_at IS NOT NULL AND NEW.decision = 'leave')
    EXECUTE FUNCTION moved_document_erased();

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
