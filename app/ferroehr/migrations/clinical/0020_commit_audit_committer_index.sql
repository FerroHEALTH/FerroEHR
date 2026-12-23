-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: from a committer to the audits they committed (#8125).
--
-- A query over the whole store that keeps the versions of a few committers
-- names the party a committer refers to (AUDIT_DETAILS.committer,
-- PARTY_PROXY.external_ref: RM common master04 §Audit Details). A committer
-- outside a patient context is one row of commit_audit_shared for each
-- distinct content, and one in a patient context is on the audit itself.
--
-- The index on commit_audit_shared is written when a new part is stored and
-- by no other commit, and the partial one only by a commit in a patient
-- context. The audits of a shared part are read through the part and their
-- commit time in one index, which takes the place of the index on the commit
-- time alone, so a commit writes as many indexes as before; a skip scan over
-- the parts still reads a range of commit times (PostgreSQL 18, "Multicolumn
-- Indexes").
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = clinical, ext, public.

DROP INDEX idx_commit_audit_time_committed;

CREATE INDEX idx_commit_audit_shared_time ON commit_audit_facts (shared, time_committed);

CREATE INDEX idx_commit_audit_shared_committer
    ON commit_audit_shared ((committer #>> '{external_ref,id,value}'))
    WHERE committer IS NOT NULL;

CREATE INDEX idx_commit_audit_committer
    ON commit_audit_facts ((committer #>> '{external_ref,id,value}'))
    WHERE committer IS NOT NULL;
