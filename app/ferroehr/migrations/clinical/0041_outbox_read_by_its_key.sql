-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the outbox is read by its key alone (#8510).
--
-- The index on the commit time of an outbox row goes, so a commit that writes
-- one writes one index entry fewer. The retention prune, its reader, takes the
-- oldest rows by the primary key: a row's seq follows its time but for commits
-- of the same moment. The drop is a file of its own: it waits for the commits
-- under way, and no other lock is held meanwhile.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = clinical, ext, public.

DROP INDEX idx_event_outbox_committed;
