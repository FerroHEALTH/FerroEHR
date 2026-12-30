-- no-transaction
-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: an erasure finds an archived version that names an audit by an index (#8775).
--
-- The erasure of an EHR (GDPR Art. 17) asks for a version that still names one of
-- the audits it deletes. Without the index that reads the archive of all others
-- whole. A commit writes no entry: it writes the hot tier. The move of an EHR to the
-- archive writes one for each version.
--
-- The build reads the table twice and holds back no commit, no archiving and no
-- erasure (PostgreSQL 18, "Building Indexes Concurrently"). It runs in no
-- transaction, so this file is that one statement; crate::db::lock_wait drops what
-- a build that was cut off left and starts it again.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_version_cold_commit_audit
    ON version_cold (commit_audit_id);
