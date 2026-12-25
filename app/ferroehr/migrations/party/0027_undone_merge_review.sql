-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: an undone merge is looked at by a person (#8332).
--
-- While a merge stands, a lookup of either person arrives at the survivor's
-- record, so what is written about the other goes there. Undoing it gives the
-- record subjects back and moves no document. The merge row keeps what a review
-- of those documents needs: from when it stood, and whose record was whose.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

ALTER TABLE pmir_merge
    -- From when the index may have answered the survivor for the merged person;
    -- NULL on a merge applied before this was kept, whose message says when.
    ADD COLUMN stood_from        timestamptz,
    -- The record subjects the survivor declared of its own when it was applied,
    -- as [[namespace, id], …]; NULL on a merge applied before this was kept.
    ADD COLUMN survivor_subjects jsonb,
    -- NULL until an undone merge was looked into; 'open' while a person has to
    -- decide something, 'closed' once nothing is left.
    ADD COLUMN review            text,
    -- When the server last looked into it: a system that moves its own documents
    -- closes an open review without anybody calling here.
    ADD COLUMN review_seen_at    timestamptz,
    -- Who closed a review that names no document to decide on, and why.
    ADD COLUMN review_closed_by  text,
    ADD COLUMN review_reason     text,
    ADD CONSTRAINT ck_pmir_merge_review
        CHECK (review IS NULL OR (review IN ('open', 'closed') AND reverted_by IS NOT NULL));
CREATE INDEX ix_pmir_merge_unreviewed ON pmir_merge (applied_at)
    WHERE reverted_by IS NOT NULL AND review IS DISTINCT FROM 'closed';
COMMENT ON COLUMN pmir_merge.review IS 'Whether a person still has to look at what was written while the undone merge stood; our own design.';
