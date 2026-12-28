-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the stored compositions that name no template are listed once.
--
-- The import of an earlier release candidate leaves version.template_id empty.
-- This file lists each object with such a version (version_without_template), and
-- the start of the server fills them. The trigger of the file before is in force
-- by now and waited for every commit that was open, so no version falls between
-- the two.
--
-- It is a file of its own, so that the read runs under no lock of the file before:
-- it reads the version table once, takes the lock of a SELECT on it, and commits
-- and reads go on beside it.
--
-- No openEHR spec governs an upgrade: our own design.
--
-- Runs with search_path = clinical, ext, public.

INSERT INTO version_without_template (vo_id)
SELECT DISTINCT vo_id FROM version
 WHERE kind = 'COMPOSITION' AND template_id IS NULL AND body IS NOT NULL
    ON CONFLICT DO NOTHING;
