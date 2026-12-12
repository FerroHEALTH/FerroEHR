-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the head row keeps its trunk head's origins (#7556).
--
-- A read judges an object by its trunk head's originating systems, which it
-- read from the head's version row in a probe of its own; the commit that
-- moves the trunk head now writes them onto the head row beside the template
-- and the root archetype, so the read takes them from the row it reads
-- anyway. The column is in no index, so a commit still updates the head row
-- heap-only (PostgreSQL 18, "Heap-Only Tuples (HOT)"). No openEHR spec
-- governs storage: our own design.

ALTER TABLE vo_head ADD COLUMN origins jsonb;

UPDATE vo_head h SET origins = v.origins
  FROM version v
 WHERE v.tier = h.tier AND v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version
   AND v.origins IS NOT NULL;

COMMENT ON COLUMN vo_head.origins IS 'The distinct originating systems of the trunk head''s body, as its version row keeps them; NULL as on that row. A read judges the object by them. Our own storage design.';
