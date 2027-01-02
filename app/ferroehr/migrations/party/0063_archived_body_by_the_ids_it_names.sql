-- no-transaction
-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: an erasure finds the archived versions whose body names a party by an index (#8785).
--
-- The erasure of a party (GDPR Art. 17) deletes each PARTY_RELATIONSHIP that names it.
-- Without the index it reads every node of every party. ids_named (0061) gives the ids.
-- The index holds each relationship, each ROLE, and each other body with a PARTY_REF or
-- with relationships. A PARTY_REF has a namespace (BASE base_types, OBJECT_REF), which a
-- draft may lack (RM common master06, Incomplete Content), so "namespace" alone would
-- miss a draft. A query names a part of the condition too, or it cannot use the index.
--
-- A commit writes no entry: it writes the hot tier. The move of a party to the archive
-- writes one for each id a body names.
--
-- The build holds back no commit, no archiving and no erasure (PostgreSQL 18,
-- "Building Indexes Concurrently"). It runs in no transaction, so this file is that
-- one statement; crate::db::lock_wait drops what a build that was cut off left and
-- starts it again.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_version_cold_ids_named
    ON version_cold USING gin (ids_named(body)) WITH (fastupdate = off)
    WHERE kind = 'PARTY_RELATIONSHIP' OR kind = 'ROLE'
       OR strpos(body, '"namespace"') > 0 OR strpos(body, '"relationships"') > 0;
