-- no-transaction
-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: an erasure finds the archived attestations of a CONTRIBUTION by an index (#8775).
--
-- The foreign key asks the cold tier for them, once for each CONTRIBUTION that an
-- erasure deletes (GDPR Art. 17). Without the index each reads the archived
-- attestations of all others whole. A commit writes no entry: it writes the hot tier.
-- The move of an EHR to the archive writes one for each attestation.
--
-- The build reads the table twice and holds back no commit, no archiving and no
-- erasure (PostgreSQL 18, "Building Indexes Concurrently"). It runs in no
-- transaction, so this file is that one statement; crate::db::lock_wait drops what
-- a build that was cut off left and starts it again.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_vo_attestation_cold_contribution
    ON vo_attestation_cold (contribution_id);
