-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: no version keeps the answer whether RM 1.1 can express it (#8558).
--
-- A commit under spec_profile = "stable" stored "yes" without asking, so a
-- version can hold content of RM 1.2 and be served as released content. The
-- commit now asks, and refuses. Nothing tells the answers that were asked for
-- from those that were not, so all of them go: a version without an answer is
-- judged when the stable profile reads it, and the default profile never looks.
--
-- The party domain needs none of this: all that differs for a party between the
-- two releases is reverse_relationships, which no stored party holds.
--
-- The column is made anew, which writes no row of the table. Both statements
-- lock it until the file ends.
--
-- No openEHR spec governs runtime generation selection: our own design.
--
-- Runs with search_path = clinical, ext, public.

ALTER TABLE version DROP COLUMN stable_compatible;
ALTER TABLE version ADD COLUMN stable_compatible boolean;
COMMENT ON COLUMN version.stable_compatible IS 'Whether the RELEASED openEHR generation set can express this version''s body; NULL = unstamped, assessed at read. No openEHR spec governs runtime generation selection — our own design.';
