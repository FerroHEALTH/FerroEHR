-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the erasure of an EHR reaches every record one of its documents was moved
-- from, also over several moves and by a move that stopped half way, and names each
-- such document for the journal of withdrawals, so a restore of a backup from before
-- the move takes its content out again (#8711, GDPR Art. 17).
--
-- No openEHR spec governs a physical deletion or a restore: our own design.
--
-- Runs with search_path = clinical, ext, public.

-- The moves that brought a document into one of the EHRs, from where it moved on,
-- or out of one, to an EHR that is not among them: whose it is today, and as which version.
-- The row of a document of an erased EHR stays, so the line of that EHR names where it went.
-- A copy is the other person's once it is written, also where the move stopped after it.
CREATE FUNCTION moved_through(p_ehrs uuid[])
    RETURNS TABLE (merge_id uuid, vo_id uuid, to_ehr_id uuid, moved_to text)
    LANGUAGE sql STABLE ROWS 5
    AS $$
    WITH RECURSIVE n AS (
        SELECT u.merge_id, u.vo_id, u.to_ehr_id, u.moved_to
          FROM clinical.undone_merge_decision u
         WHERE (u.to_ehr_id = ANY (p_ehrs) OR u.ehr_id = ANY (p_ehrs))
           AND u.decision = 'move' AND u.moved_to IS NOT NULL
        UNION
        SELECT n.merge_id, n.vo_id, u.to_ehr_id, u.moved_to
          FROM n JOIN clinical.undone_merge_decision u ON u.ehr_id = n.to_ehr_id
           AND u.vo_id::text = split_part(n.moved_to, '::', 1)
           AND u.decision = 'move' AND u.moved_to IS NOT NULL
         WHERE n.to_ehr_id = ANY (p_ehrs))
    SELECT n.merge_id, n.vo_id, n.to_ehr_id, n.moved_to FROM n
     WHERE n.to_ehr_id <> ALL (p_ehrs)
$$;
REVOKE ALL ON FUNCTION moved_through(uuid[]) FROM PUBLIC;
COMMENT ON FUNCTION moved_through(uuid[]) IS 'The moves after an undone merge whose document went from one of the EHRs to another person, with where it is. Our own design (#8711).';

-- The moves that brought a document into one of the EHRs, whether or not they ended, and
-- those that brought it into the record it was moved from; without the documents that moved
-- on, which are another person's. It names its table by schema
-- and sets no search_path, so PostgreSQL inlines it into the statement that calls it.
CREATE FUNCTION moved_into(p_ehrs uuid[])
    RETURNS TABLE (merge_id uuid, vo_id uuid, ehr_id uuid, done_at timestamptz)
    LANGUAGE sql STABLE ROWS 5
    AS $$
    WITH RECURSIVE m AS (
        SELECT u.merge_id, u.vo_id, u.ehr_id, u.done_at
          FROM clinical.undone_merge_decision u WHERE u.to_ehr_id = ANY (p_ehrs)
           AND NOT EXISTS (SELECT 1 FROM clinical.moved_through(p_ehrs) o
                            WHERE o.merge_id = u.merge_id AND o.vo_id = u.vo_id)
        UNION
        SELECT u.merge_id, u.vo_id, u.ehr_id, u.done_at
          FROM m JOIN clinical.undone_merge_decision u ON u.to_ehr_id = m.ehr_id
           AND split_part(u.moved_to, '::', 1) = m.vo_id::text)
    SELECT m.merge_id, m.vo_id, m.ehr_id, m.done_at FROM m
$$;
REVOKE ALL ON FUNCTION moved_into(uuid[]) FROM PUBLIC;
COMMENT ON FUNCTION moved_into(uuid[]) IS 'The moves after an undone merge that brought a document into one of the EHRs, over every record it passed. Our own design (#8711).';
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT EXECUTE ON FUNCTION moved_into(uuid[]), moved_through(uuid[]) TO ferroehr_clinical;
    END IF;
END
$$;

-- A replay that cannot tell whether a document in an erased EHR is another person's holds
-- the EHR under a restriction and leaves it to a person. The server serves the others.
ALTER TABLE withdrawal ADD COLUMN held boolean NOT NULL DEFAULT false;
COMMENT ON COLUMN withdrawal.held IS 'Whether an erased EHR waits for a person with its record under a restriction as a whole, which keeps no server from starting. It stays set once the act is closed, until the record is gone. Our own design (#8711).';
CREATE INDEX ix_withdrawal_held ON withdrawal (object_id) WHERE held;

-- v6.0.0-rc21 and before deleted the moves of an EHR with it, and a replay registers one it
-- did not hold: neither row says that nothing had moved on.
ALTER TABLE ehr_deletion ADD COLUMN moves_named boolean NOT NULL DEFAULT false;
COMMENT ON COLUMN ehr_deletion.moves_named IS 'Whether undone_merge_decision has each document that had moved on from the EHR to another person when it was erased. Our own design (#8711).';

-- A move that stopped half way is settled by the erasure too.
DROP TRIGGER moved_document_erased ON undone_merge_decision;
CREATE TRIGGER moved_document_erased AFTER UPDATE OF decision ON undone_merge_decision
    FOR EACH ROW
    WHEN (OLD.decision = 'move' AND NEW.decision = 'leave')
    EXECUTE FUNCTION moved_document_erased();

-- A document that still stands in the first record, whose move stopped before its deletion,
-- is a deleted one once it is emptied. By name this runs after moved_document_erased.
CREATE FUNCTION moved_document_erased_head() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    UPDATE vo_head h
       SET lifecycle_state = '523', template_id = NULL, root_archetype = NULL, episodes = NULL
      FROM version v
     WHERE h.vo_id = OLD.vo_id AND h.lifecycle_state <> '523'
       AND v.tier = h.tier AND v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version
       AND v.lifecycle_state = '523';
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION moved_document_erased_head() FROM PUBLIC;
COMMENT ON FUNCTION moved_document_erased_head() IS 'Has the head of a document say that it is deleted once its newest version is emptied. Our own design (#8711).';
CREATE TRIGGER moved_document_erased_head AFTER UPDATE OF decision ON undone_merge_decision
    FOR EACH ROW
    WHEN (OLD.decision = 'move' AND NEW.decision = 'leave')
    EXECUTE FUNCTION moved_document_erased_head();

-- The documents that were moved twice and whose last record was erased before this: the
-- copy in the middle is emptied and the first record is not.
WITH RECURSIVE left_full AS (
    SELECT u.merge_id, u.vo_id, u.ehr_id
      FROM undone_merge_decision e JOIN undone_merge_decision u ON u.to_ehr_id = e.ehr_id
       AND split_part(u.moved_to, '::', 1) = e.vo_id::text
     WHERE e.decision = 'leave' AND e.moved_from IS NOT NULL
    UNION
    SELECT u.merge_id, u.vo_id, u.ehr_id
      FROM left_full e JOIN undone_merge_decision u ON u.to_ehr_id = e.ehr_id
       AND split_part(u.moved_to, '::', 1) = e.vo_id::text)
UPDATE undone_merge_decision u SET decision = 'leave', to_ehr_id = NULL, moved_to = NULL, reason = ''
  FROM left_full f
 WHERE (u.merge_id, u.vo_id) = (f.merge_id, f.vo_id) AND u.done_at IS NOT NULL;

-- Every document emptied before this, for the journal: no line names it yet.
INSERT INTO withdrawal_note (object_id)
SELECT DISTINCT u.vo_id FROM undone_merge_decision u
 WHERE u.decision = 'leave' AND u.moved_from IS NOT NULL
   AND (SELECT h.kept FROM withdrawal_head h);
