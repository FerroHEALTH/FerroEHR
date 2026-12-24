-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: every version has the commit time of its audit (#8292).
--
-- version.committed_at is the time_committed of the version's commit audit,
-- which every writer copies (RM common master06 §Committal and Audits), and a
-- query on the commit time reads it from the version alone. An import gave the
-- versions of one container times that ran up from its audit's in steps of a
-- microsecond, and an archive load stored the time the archive named. Both now
-- take the audit's, and this sets the versions they wrote before. Versions one
-- CONTRIBUTION commits share its time, and the later in the tree is in force.
--
-- The head row's committed_at is that of the trunk head.
--
-- No openEHR spec governs the copy: our own design.
--
-- Runs with search_path = clinical, ext, public.

UPDATE version v SET committed_at = a.time_committed
  FROM commit_audit_facts a
 WHERE a.id = v.commit_audit_id AND v.committed_at <> a.time_committed;

UPDATE vo_head h SET committed_at = v.committed_at
  FROM version v
 WHERE v.vo_id = h.vo_id AND v.tier = h.tier AND v.sys_version = h.trunk_head_sys_version
   AND h.committed_at <> v.committed_at;
