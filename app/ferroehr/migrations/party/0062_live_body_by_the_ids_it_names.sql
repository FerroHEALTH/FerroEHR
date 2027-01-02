-- no-transaction
-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: an erasure finds the live versions whose body names a party by an index (#8785).
--
-- The erasure of a party (GDPR Art. 17) deletes each PARTY_RELATIONSHIP that names it.
-- Without the index it reads every node of every party. ids_named (0061) gives the ids.
-- The index holds the bodies with a PARTY_REF alone: OBJECT_REF.namespace is mandatory
-- (BASE base_types, OBJECT_REF). A query names that condition too, or it cannot use
-- the index.
--
-- A commit writes one entry for each id a body names, and none for a body without a
-- PARTY_REF. Each is written where it belongs (fastupdate = off), so no commit and no
-- read pays for a list of entries that wait.
--
-- The build holds back no commit, no archiving and no erasure (PostgreSQL 18,
-- "Building Indexes Concurrently"). It runs in no transaction, so this file is that
-- one statement; crate::db::lock_wait drops what a build that was cut off left and
-- starts it again.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_version_hot_ids_named
    ON version_hot USING gin (ids_named(body)) WITH (fastupdate = off)
    WHERE strpos(body, '"namespace"') > 0;
