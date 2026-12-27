-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the index on the commit time of an audit goes (#8418).
--
-- It served the admin statistics alone, which counted commits within a range
-- of times. AQL compares a commit time on version.committed_at, and every
-- other read reaches an audit by its key. A commit writes no entry to it any
-- more.
--
-- Dropping an index locks the table until the file ends.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = clinical, ext, public.

DROP INDEX idx_commit_audit_time_brin;
