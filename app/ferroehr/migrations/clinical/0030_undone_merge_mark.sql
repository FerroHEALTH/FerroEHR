-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: an EHR says that a merge of its patient was undone and still waits
-- for a person to decide whose its documents are (#8421).
--
-- The merge and its review stand in the party domain. Whoever opens the record
-- is told by the row that is read anyway, so the mark stands on it: each merge
-- by its id alone with since when it is undone, and no person. The server writes
-- it with the undoing and takes it away with the last decision. The merges that
-- wait when this runs are in the party domain, so the first start marks them.
--
-- No openEHR spec governs it: our own design.
--
-- Runs with search_path = clinical, ext, public.

ALTER TABLE ehr ADD COLUMN undone_merges jsonb;
COMMENT ON COLUMN ehr.undone_merges IS 'The undone merges of the EHR''s subject nobody has decided on yet, pmir_merge.id of the party domain to since when, as {"<id>": "<RFC 3339 instant>"}; NULL = none. Our own design.';

-- The marked rows, of which there are next to none, found by a merge's id.
CREATE INDEX ix_ehr_undone_merges ON ehr (id) WHERE undone_merges IS NOT NULL;
