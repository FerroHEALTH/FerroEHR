-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: a document that was moved out of a record and that a restore of this store alone
-- brought back into it (#8908). The journal of withdrawals names each document that left a
-- record, and a replay notes here which of them stand there again.
--
-- No openEHR spec governs a move or a restore: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE moved_document_back (
    vo_id        uuid NOT NULL,
    ehr_id       uuid NOT NULL,
    to_ehr_id    uuid,
    became       text,
    act          uuid NOT NULL,
    since        timestamptz NOT NULL DEFAULT now(),
    dismissed_at timestamptz,
    said_by      text,
    reason       text,
    operator     text,
    CONSTRAINT pk_moved_document_back PRIMARY KEY (vo_id),
    CONSTRAINT ck_moved_document_back_went CHECK (num_nonnulls(to_ehr_id, became) IN (0, 2)),
    CONSTRAINT ck_moved_document_back_dismissed CHECK (
        num_nonnulls(dismissed_at, said_by, reason, operator) IN (0, 4))
);
CREATE INDEX ix_moved_document_back_ehr ON moved_document_back (ehr_id);
CREATE INDEX ix_moved_document_back_to ON moved_document_back (to_ehr_id) WHERE to_ehr_id IS NOT NULL;
COMMENT ON TABLE moved_document_back IS 'The documents that were moved out of a record and stand in it again after a restore, until each is moved again or deleted, or a person says that it belongs there. Our own design (#8908).';
COMMENT ON COLUMN moved_document_back.to_ehr_id IS 'The EHR it had gone to, and `became` the version it was there; NULL once that EHR is erased. Our own design (#8908).';
COMMENT ON COLUMN moved_document_back.act IS 'The line of the journal that told of it. Another line that names the document is of a later move. Our own design (#8908).';

DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE moved_document_back TO ferroehr_clinical;
    ELSE
        RAISE NOTICE 'skipping the grants of the documents that came back (roles absent: see the role block NOTICE of ext)';
    END IF;
END $do$;

-- The line of a record names what moved out of it and where that is now, so a move on, and a
-- way back, change the line of each record the document left before too. Who decides on a document again ends what was noted of it.
-- An erasure changes the row of a document that had left before, and notes the record itself.
CREATE FUNCTION document_moved() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    DELETE FROM moved_document_back b WHERE b.vo_id = NEW.vo_id;
    IF NEW.decision <> 'move' OR NEW.to_ehr_id = NEW.ehr_id
       OR (TG_OP = 'UPDATE' AND OLD.decision = 'move' AND OLD.moved_to IS NOT NULL) THEN
        RETURN NULL;
    END IF;
    INSERT INTO withdrawal_note (object_id)
    SELECT r.ehr_id FROM withdrawal_head h
     CROSS JOIN (
           WITH RECURSIVE b (ehr_id, vo_id) AS (
             SELECT NEW.ehr_id, NEW.vo_id
             UNION
             SELECT u.ehr_id, u.vo_id FROM b JOIN undone_merge_decision u ON u.to_ehr_id = b.ehr_id
                AND split_part(u.moved_to, '::', 1) = b.vo_id::text AND u.decision = 'move')
           SELECT DISTINCT b.ehr_id FROM b) r
     WHERE h.kept AND NOT h.refusing;
    IF NOT FOUND AND (SELECT h.kept FROM withdrawal_head h) THEN
        RAISE EXCEPTION 'the journal of withdrawals cannot be written, so nothing was changed'
            USING ERRCODE = 'FE361';
    END IF;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION document_moved() FROM PUBLIC;
COMMENT ON FUNCTION document_moved() IS 'Notes in withdrawal_note the EHR a document is moved out of, and each it was moved out of before; refuses the move while the journal cannot be written. Our own design (#8908).';
CREATE TRIGGER document_moved AFTER INSERT OR UPDATE OF moved_to ON undone_merge_decision
    FOR EACH ROW EXECUTE FUNCTION document_moved();

-- Whoever deletes the document has settled it, so nobody who opens the record is told any more.
CREATE FUNCTION document_back_deleted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    IF EXISTS (SELECT FROM moved_document_back b WHERE b.vo_id = NEW.vo_id) THEN
        DELETE FROM record_doubt d WHERE d.question = NEW.ehr_id AND NOT EXISTS (
            SELECT FROM moved_document_back b
              JOIN vo_head h ON h.vo_id = b.vo_id AND h.ehr_id = b.ehr_id
             WHERE b.ehr_id = NEW.ehr_id AND b.dismissed_at IS NULL
               AND h.lifecycle_state <> '523');
    END IF;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION document_back_deleted() FROM PUBLIC;
COMMENT ON FUNCTION document_back_deleted() IS 'Ends the doubt about a record with the deletion of the last document that stood in it again. Our own design (#8908).';
CREATE TRIGGER document_back_deleted AFTER UPDATE OF lifecycle_state ON vo_head
    FOR EACH ROW WHEN (NEW.lifecycle_state = '523' AND OLD.lifecycle_state <> '523')
    EXECUTE FUNCTION document_back_deleted();

-- Every record a document was moved out of before this: no line names the document yet.
INSERT INTO withdrawal_note (object_id)
SELECT DISTINCT u.ehr_id FROM undone_merge_decision u JOIN ehr e ON e.id = u.ehr_id
 WHERE u.decision = 'move' AND u.moved_to IS NOT NULL
   AND (SELECT h.kept FROM withdrawal_head h);
