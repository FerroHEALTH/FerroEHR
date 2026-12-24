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
-- context. idx_commit_audit_shared is written by every commit and takes the
-- place of the index on the commit time: its key pads to the same 8 bytes, so
-- a commit writes as many index bytes as before.
--
-- A range of commit times, as the admin statistics ask it, reads the BRIN
-- index: the audits are appended in commit order, the case BRIN is for
-- (PostgreSQL 18, "BRIN Indexes"). A commit writes to it only while the
-- newest range is summarised and not yet full, after a VACUUM; ranges of 16
-- pages keep that span short.
--
-- The builds hold commits back and let reads go on. Dropping an index locks
-- the table for reads as well until the file ends, so it comes last.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE INDEX idx_commit_audit_shared ON commit_audit_facts (shared);

CREATE INDEX idx_commit_audit_time_brin
    ON commit_audit_facts USING brin (time_committed) WITH (pages_per_range = 16);

CREATE INDEX idx_commit_audit_shared_committer
    ON commit_audit_shared ((committer #>> '{external_ref,id,value}'))
    WHERE committer IS NOT NULL;

CREATE INDEX idx_commit_audit_committer
    ON commit_audit_facts ((committer #>> '{external_ref,id,value}'))
    WHERE committer IS NOT NULL;

DROP INDEX idx_commit_audit_time_committed;
