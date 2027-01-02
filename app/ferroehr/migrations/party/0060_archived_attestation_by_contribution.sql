-- no-transaction
-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: an erasure finds an archived attestation of a CONTRIBUTION by an index (#8785).
--
-- The erasure of a party (GDPR Art. 17) and the foreign key to contribution ask the
-- cold tier for them. Without the index each reads the archived attestations of all
-- others whole. A commit writes no entry: it writes the hot tier. The move of a party
-- to the archive writes one for each attestation.
--
-- The build holds back no commit, no archiving and no erasure (PostgreSQL 18,
-- "Building Indexes Concurrently"). It runs in no transaction, so this file is that
-- one statement; crate::db::lock_wait drops what a build that was cut off left and
-- starts it again.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_vo_attestation_cold_contribution
    ON vo_attestation_cold (contribution_id);
