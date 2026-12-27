-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the heads without a root archetype are filled once.
--
-- The archive load of a release candidate before 6.0.0-rc18 writes the head row
-- of an object without the root archetype of its content. This file looks once
-- whether a head that is not logically deleted names none, and if so leaves the
-- step open. The server then fills those heads from the root nodes at its start,
-- in small transactions, and closes the step when it has passed every head.
--
-- The look reads the head table once at most and holds no commit back.
--
-- No openEHR spec governs an upgrade or the head row: our own design.
--
-- Runs with search_path = party, ext, public.

INSERT INTO party_pending_step (step)
SELECT 'head_archetypes'
 WHERE EXISTS (SELECT 1 FROM vo_head
                WHERE root_archetype IS NULL AND lifecycle_state <> '523');

COMMENT ON COLUMN party_pending_step.step IS 'The step: memberships_apart stores the memberships party heads hold as PARTY_RELATIONSHIPs of their own; head_archetypes fills the root archetype of the head rows that name none for content they have (#8463).';
