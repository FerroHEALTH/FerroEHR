-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: an EHR says that it was archived, and since when (#8224).
--
-- AQL reads the hot tier alone, so every query over an archived EHR answers
-- no rows, as it does for an empty one. The mark tells the two apart. It is
-- set by the archive of the EHR and cleared by its restore. A write that
-- brings one object back leaves it, since the rest is still archived.
--
-- It is the same for every reader and says nothing of what was archived, so it
-- cannot show that some content is restricted or withheld (EHDS Art. 8).
--
-- No openEHR spec governs storage tiering: our own design.
--
-- Runs with search_path = clinical, ext, public.

ALTER TABLE ehr ADD COLUMN archived_at timestamptz;
COMMENT ON COLUMN ehr.archived_at IS 'When the EHR was archived: the earliest vo_head.archived_at of its cold objects, written by the archive, the restore and the load of an EHR and by no commit; NULL = not archived. Our own design.';

UPDATE ehr e SET archived_at = c.archived_at
FROM (SELECT ehr_id, min(archived_at) AS archived_at
      FROM vo_head WHERE tier = 'cold' AND ehr_id IS NOT NULL
      GROUP BY ehr_id) c
WHERE e.id = c.ehr_id;
