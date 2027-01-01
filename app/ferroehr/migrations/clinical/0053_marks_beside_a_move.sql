-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1
-- clinical: which marks somebody set on a document after it was moved to another record, and
-- who said that the copy needs which of them not (#8907). The row of the move has them, so
-- what erases or restores the move takes them along.
--
-- No openEHR spec governs it: our own design.
--
-- Runs with search_path = clinical, ext, public.
ALTER TABLE undone_merge_decision
    ADD COLUMN not_on_copy text[] NOT NULL DEFAULT '{}',
    ADD COLUMN copy_held_until timestamptz,
    ADD COLUMN dismissed jsonb NOT NULL DEFAULT '[]',
    ADD CONSTRAINT ck_undone_merge_decision_not_on_copy
        CHECK (not_on_copy <@ ARRAY['restriction', 'retention-hold']);
CREATE INDEX ix_undone_merge_decision_not_on_copy ON undone_merge_decision (merge_id)
    WHERE not_on_copy <> '{}';
COMMENT ON COLUMN undone_merge_decision.not_on_copy IS 'The marks set on the document after its move that the copy does not have and nobody dismissed. Our own design (#8907).';
COMMENT ON COLUMN undone_merge_decision.copy_held_until IS 'Until when the copy is held from its patient because a professional held the document back after its move; NULL when none did. Our own design (#8907).';
COMMENT ON COLUMN undone_merge_decision.dismissed IS 'The marks an operator said the copy does not need, each time with who decided it, when and why; an erasure takes the reasons out. Our own design (#8907).';
