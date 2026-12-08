-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the EHRs whose settings set a party aside are found by index (#7263).
--
-- storage::subject_ehrs::subjects_naming asks which EHRs' settings facts
-- hold one of the caller's parties. With no index on facts every call read
-- every settings row. A GIN index with the jsonb_path_ops class serves the
-- containment test facts @> '["<party>"]' (PostgreSQL 19 docs, jsonb
-- Indexing) and keeps one four-byte hash per array element, the smallest
-- entry a settings write adds. The pending list is held to its floor of
-- 64 kB, so a read between two vacuums scans at most eight pending pages
-- (PostgreSQL 19 docs, GIN Fast Update Technique).
--
-- No openEHR spec governs the projection: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE INDEX ix_access_settings_facts ON access_settings
    USING gin (facts jsonb_path_ops) WITH (gin_pending_list_limit = 64);

COMMENT ON INDEX ix_access_settings_facts IS
    'The settings facts by element, for the EHRs whose settings set one of a caller''s parties aside (storage::subject_ehrs::subjects_naming). Our own design.';
