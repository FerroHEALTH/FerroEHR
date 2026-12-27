-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the heads without a root archetype are filled once.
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
-- Runs with search_path = clinical, ext, public.

ALTER TABLE access_projection_state
    ADD COLUMN heads_without_archetype boolean NOT NULL DEFAULT false;
COMMENT ON TABLE access_projection_state IS 'What the server has still to fill at its start for the access decision. Our own design.';
COMMENT ON COLUMN access_projection_state.filled_at IS 'When the access projection was last filled from the stored EHR_ACCESS versions; NULL until the first boot fills it.';
COMMENT ON COLUMN access_projection_state.heads_without_archetype IS 'Whether head rows may still name no root archetype for content they have (vo_head.root_archetype), which the access decision compares; the start fills them and sets this to false. Our own design (#8463).';

UPDATE access_projection_state SET heads_without_archetype = true
 WHERE EXISTS (SELECT 1 FROM vo_head
                WHERE root_archetype IS NULL AND lifecycle_state <> '523');
