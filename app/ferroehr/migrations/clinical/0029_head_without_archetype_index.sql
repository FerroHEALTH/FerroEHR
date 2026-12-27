-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the heads that name no root archetype are found without a scan.
--
-- Every start looks for a head row whose version has content and that names no
-- root archetype, and fills it from the root node. The index holds the rows
-- that name none and no other: beside those, the logically deleted objects.
--
-- The build reads the head table once and holds commits back meanwhile. A
-- commit that keeps the root archetype of an object still updates its head row
-- heap-only (PostgreSQL 18, "Heap-Only Tuples (HOT)"); the one that deletes the
-- object, or gives it another root archetype, writes index entries.
--
-- No openEHR spec governs indexes or the head row: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE INDEX idx_vo_head_no_archetype ON vo_head (vo_id) WHERE root_archetype IS NULL;
