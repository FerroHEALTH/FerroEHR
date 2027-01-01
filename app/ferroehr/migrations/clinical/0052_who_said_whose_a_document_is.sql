-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: who said whose a document of a record in doubt is, by name and role, beside the
-- operator who moved it (#8847). It is no word about the patient, so an erasure keeps it.
--
-- No openEHR spec governs it: our own design.
--
-- Runs with search_path = clinical, ext, public.

ALTER TABLE undone_merge_decision ADD COLUMN said_by text;
COMMENT ON COLUMN undone_merge_decision.said_by IS 'Who said whose the document is, by name and role, for a move out of a record two patients can be of; NULL for a decision on an undone merge. Our own design (#8847).';
