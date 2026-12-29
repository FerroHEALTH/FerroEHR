-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: version has the column its clinical twin has, because one statement
-- reads both (#8558).
--
-- No version here is marked. All that differs for a party between RM 1.1 and
-- RM 1.2 is reverse_relationships, which no stored party holds, so its
-- stable_compatible is right. The column is NULL everywhere and no row is
-- written. No openEHR spec governs runtime generation selection: our own design.
--
-- Runs with search_path = party, ext, public.

ALTER TABLE version ADD COLUMN stamp_unasked boolean;
COMMENT ON COLUMN version.stamp_unasked IS 'True on a version whose stable_compatible may say true though nobody asked; no version of this domain is marked. No openEHR spec governs runtime generation selection: our own design.';
