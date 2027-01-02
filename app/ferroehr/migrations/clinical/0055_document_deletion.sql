-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the documents whose content was erased, by id, as ehr_deletion remembers an EHR
-- and party.party_deletion a party, so that an extract, an older dump and a restore do not
-- bring one back (#8829, GDPR Art. 17).
--
-- The row holds the id and the time and nothing else. It names no record, no person, no
-- template and no reason, and the id is a UUID, so the row says nothing by itself;
-- without the id nobody could keep what was erased from coming back (GDPR Art.
-- 5(1)(c) and 5(2)).
--
-- No openEHR spec governs a physical deletion: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE document_deletion (
    vo_id      uuid NOT NULL,
    deleted_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT pk_document_deletion PRIMARY KEY (vo_id)
);
COMMENT ON TABLE document_deletion IS 'One row per document whose content was erased with the EHR it was moved to: its id and when, nothing of its record or its person. An import, a load and a replay ask it. Kept so that the erasure is kept to and can be shown (GDPR Art. 17(3)(b), 5(2)), as long as a dump, a backup or an extract with the document can exist (Art. 5(1)(e)). Our own design (#8829).';
COMMENT ON COLUMN document_deletion.deleted_at IS 'When it was erased; of one that was erased before this table was made, when the table was. Our own design (#8829).';

DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT SELECT, INSERT, UPDATE ON TABLE document_deletion TO ferroehr_clinical;
    ELSE
        RAISE NOTICE 'skipping the grants of the register of erased documents (roles absent: see the role block NOTICE of ext)';
    END IF;
END $do$;

-- The change that has moved_document_erased empty a document registers it. One that is there
-- keeps its time: a load empties a document that was erased before.
CREATE FUNCTION moved_document_registered() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    INSERT INTO document_deletion (vo_id) VALUES (NEW.vo_id)
    ON CONFLICT (vo_id) DO NOTHING;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION moved_document_registered() FROM PUBLIC;
COMMENT ON FUNCTION moved_document_registered() IS 'Holds a document in document_deletion once its content is erased with the EHR it was moved to. Our own design (#8829).';
CREATE TRIGGER moved_document_registered AFTER UPDATE OF decision ON undone_merge_decision
    FOR EACH ROW
    WHEN (OLD.decision = 'move' AND NEW.decision = 'leave' AND OLD.moved_from IS NOT NULL)
    EXECUTE FUNCTION moved_document_registered();

-- Those erased before this that a record still names. The server registers the others from
-- their lines when it starts with the journal of withdrawals.
INSERT INTO document_deletion (vo_id)
SELECT DISTINCT u.vo_id FROM undone_merge_decision u
 WHERE u.decision = 'leave' AND u.moved_from IS NOT NULL;
