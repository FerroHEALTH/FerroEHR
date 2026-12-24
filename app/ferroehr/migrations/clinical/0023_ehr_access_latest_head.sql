-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the head of an EHR_ACCESS is its latest version.
--
-- The settings in force are those of the version added last, on the trunk or a
-- branch (RM common, VERSIONED_OBJECT.latest_version). The head row named the
-- latest of the trunk, so this moves it where a branch is newer; versions one
-- import added are told apart by the time each was made where it came from.
-- Where the projection does not hold that version, it is filled again at the
-- next boot.
--
-- No openEHR spec governs the head row or the projection: our own design.
--
-- Runs with search_path = clinical, ext, public.

WITH latest AS (
    SELECT h.vo_id, l.sys_version, l.content_key, l.lifecycle_state, l.committed_at, l.tier
      FROM vo_head h
      JOIN LATERAL (
           SELECT v.sys_version, v.content_key, v.lifecycle_state, v.committed_at, v.tier
             FROM version v
            WHERE v.vo_id = h.vo_id
              AND NOT EXISTS (SELECT 1 FROM version s
                               WHERE s.vo_id = v.vo_id AND s.branch_number = v.branch_number
                                 AND (v.branch_number = 0
                                      OR (s.trunk_version = v.trunk_version
                                          AND s.creating_system_id = v.creating_system_id))
                                 AND s.sys_version > v.sys_version)
            ORDER BY v.committed_at DESC,
                     coalesce(openehr_timestamp(
                         v.wrapped_original #>> '{commit_audit,time_committed,value}'),
                         v.committed_at) DESC,
                     v.sys_version DESC
            LIMIT 1
      ) l ON true
     WHERE h.kind = 'EHR_ACCESS' AND h.head_sys_version <> h.trunk_head_sys_version
), moved AS (
    UPDATE vo_head h
       SET trunk_head_sys_version = l.sys_version, trunk_head_content_key = l.content_key,
           lifecycle_state = l.lifecycle_state, committed_at = l.committed_at,
           root_archetype = (SELECT coalesce(n.data ->> 'archetype_node_id',
                                             ext.node_archetype_node_id(n.archetype, n.rm_version))
                               FROM node n
                              WHERE n.tier = l.tier AND n.vo_id = l.vo_id
                                AND n.sys_version = l.content_key AND n.num = 0)
      FROM latest l
     WHERE h.vo_id = l.vo_id
    RETURNING h.vo_id, l.sys_version
)
UPDATE access_projection_state SET filled_at = NULL
 WHERE EXISTS (SELECT 1 FROM moved m
                WHERE NOT EXISTS (SELECT 1 FROM access_settings s
                                   WHERE s.vo_id = m.vo_id AND s.sys_version = m.sys_version));

COMMENT ON COLUMN vo_head.trunk_head_sys_version IS 'The version every read of the latest one answers: the greatest sys_version on the trunk for a COMPOSITION, an EHR_STATUS and a FOLDER, and for an EHR_ACCESS the version added last on any lineage (RM common, VERSIONED_OBJECT.latest_version).';
