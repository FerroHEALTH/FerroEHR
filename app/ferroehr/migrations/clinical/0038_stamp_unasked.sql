-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: which versions carry an answer nobody asked for (#8558).
--
-- A commit under spec_profile = "stable" stored stable_compatible = true without
-- asking, so a version can hold content of RM 1.2 and be served as released
-- content. The commit now asks, and refuses. Nothing in the column tells the
-- answers that were asked for from those that were not. stamp_unasked does: every
-- version that stands when this file runs reads true, and a "yes" beside it is no
-- answer, so the stable profile judges the version when it reads it. The default
-- profile never looks.
--
-- The value stands in the catalogue (PostgreSQL 18, §5.7.1, Adding a Column), so
-- no row is rewritten. The default goes again, so a later version holds a NULL,
-- which takes no byte. Both statements lock the table until the file ends.
--
-- No openEHR spec governs runtime generation selection: our own design.
--
-- Runs with search_path = clinical, ext, public.

ALTER TABLE version ADD COLUMN stamp_unasked boolean DEFAULT true;
ALTER TABLE version ALTER COLUMN stamp_unasked DROP DEFAULT;
COMMENT ON COLUMN version.stamp_unasked IS 'True on a version whose stable_compatible may say true though nobody asked: a true beside it is assessed at read. NULL on every later version. No openEHR spec governs runtime generation selection: our own design.';
