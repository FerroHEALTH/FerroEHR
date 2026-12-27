-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: a version at a time is found on every line of the tree.
--
-- The version of an object that was its latest at an instant can be on the
-- trunk or on a branch (RM common, VERSIONED_OBJECT.latest_version), so the
-- index a read at an instant enters holds the branch versions too. It has the
-- same key as the one it replaces, and a commit writes one entry as before.
--
-- The predicate holds for every row: a commit time is a real instant, the
-- server's clock or a time the archive load has parsed, never an infinity. It
-- is there for the planner, which takes a partial index only for a statement
-- that states its predicate. A read at an instant does (at_or_before! in
-- crate::storage), and a read of the latest version does not, so the latter
-- keeps to its key instead of walking every version of the object. It is a
-- function so that nothing else states it: PostgreSQL proves a comparison with
-- -infinity from any range of commit times, and version 19 drops IS NOT NULL
-- on a NOT NULL column.
--
-- The build reads the version table once and sorts 24 bytes a row. It holds
-- commits back and lets reads go on. Dropping an index locks the table for
-- reads as well until the file ends, so it comes last.
--
-- The head rows themselves are brought to the latest version at the start of
-- the server, by the one rule that also serves an import.
--
-- No openEHR spec governs indexes or the head row: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE INDEX idx_version_hot_at_time
    ON version_hot (vo_id, committed_at DESC) WHERE isfinite(committed_at);

COMMENT ON COLUMN vo_head.trunk_head_sys_version IS 'The version every read of the latest one answers: the version added last, on the trunk or a branch (RM common, VERSIONED_OBJECT.latest_version).';
COMMENT ON COLUMN vo_head.trunk_head_content_key IS 'The version.content_key of the version trunk_head_sys_version names: the sys_version whose node rows hold its content. A LATEST_VERSION read joins the node rows on it. Our own storage design.';
COMMENT ON COLUMN vo_head.head_sys_version IS 'The highest sys_version of the object, which the next commit counts on from. After an import that brought several lines at once it can be another version than the latest one.';
COMMENT ON COLUMN vo_head.root_archetype IS 'The archetype_node_id of the root node of the version the head names, as committed; NULL when that version carries no content. The access condition of a query compares it. Our own storage design.';

DROP INDEX idx_version_hot_trunk_at_time;
