-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: one EHR-ordered index for an EHR's entries and roots (#7553).
--
-- A statement over named EHRs reads the EHR's rows of the contained entry's
-- type and archetype, and its compositions' roots, in one range of this index
-- each, index-only: the archetype's parts are key columns, so the subsumption
-- test (an entity, a major version and a concept or its `concept-` children)
-- bounds the range, and the version, the nested-set interval and the start
-- time come from the index. It replaces idx_node_hot_ehr_type, whose keys it
-- leads with, and idx_node_hot_arch_subsume, whose population entry a skip
-- scan over the EHRs takes now (PostgreSQL 18, "Multicolumn Indexes"). The
-- partial predicate is idx_node_hot_ehr_type's, so the same rows are indexed.
-- Node rows are written once and never updated, so the insert-driven vacuum
-- keeps their pages all-visible (PostgreSQL 18, "Index-Only Scans and
-- Covering Indexes").
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = clinical, ext, public.

DROP INDEX idx_node_hot_ehr_type;
DROP INDEX idx_node_hot_arch_subsume;

CREATE INDEX idx_node_hot_ehr_entry
    ON node_hot (ehr_id, rm_type, arch_entity, arch_major, arch_concept text_pattern_ops)
    INCLUDE (archetype, tier, vo_id, sys_version, num, num_cap, context_start)
    WHERE rm_type NOT IN ('ELEMENT', 'ITEM_TREE', 'ITEM_LIST', 'ITEM_SINGLE', 'ITEM_TABLE',
                          'HISTORY', 'POINT_EVENT', 'INTERVAL_EVENT', 'EVENT_CONTEXT',
                          'ACTIVITY');
