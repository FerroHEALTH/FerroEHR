-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: an erasure finds what it asks of the cold tier by an index (#8775).
--
-- The erasure of an EHR (GDPR Art. 17) asks the archive for the versions of the EHR,
-- for the attestations of each CONTRIBUTION that goes, which the foreign key checks,
-- and for a version that still names one of its audits. Without these indexes each
-- of these reads the archive of all others whole.
--
-- A commit writes none of them: it writes the hot tier. The move of an EHR to the
-- cold tier writes one entry in the first two for each version and one in the
-- third for each attestation, of 28 bytes at most beside the free space of its pages.
--
-- Each build reads its table once. It holds back a move to or from the cold tier
-- and an erasure until the file ends, and lets reads and commits go on.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE INDEX idx_version_cold_ehr ON version_cold (ehr_id);
CREATE INDEX idx_version_cold_commit_audit ON version_cold (commit_audit_id);
CREATE INDEX idx_vo_attestation_cold_contribution ON vo_attestation_cold (contribution_id);
