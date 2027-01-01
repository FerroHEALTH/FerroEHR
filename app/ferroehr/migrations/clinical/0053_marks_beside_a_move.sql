-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: which marks somebody set on a document after it was moved to another record, and
-- who said that the copy needs none (#8907). The row of the move has them, so what erases or
-- restores the move takes them along.
--
-- No openEHR spec governs it: our own design.
--
-- Runs with search_path = clinical, ext, public.

ALTER TABLE undone_merge_decision
    ADD COLUMN not_on_copy text[] NOT NULL DEFAULT '{}',
    ADD COLUMN dismissed_at timestamptz,
    ADD COLUMN dismissed_by text,
    ADD COLUMN dismissed_said_by text,
    ADD COLUMN dismissed_reason text,
    ADD CONSTRAINT ck_undone_merge_decision_not_on_copy
        CHECK (not_on_copy <@ ARRAY['restriction', 'retention-hold', 'access-delay']);
COMMENT ON COLUMN undone_merge_decision.not_on_copy IS 'The marks set on the document after its move that the copy does not have and nobody dismissed. Our own design (#8907).';
COMMENT ON COLUMN undone_merge_decision.dismissed_at IS 'When an operator said that the copy needs no such mark. Our own design (#8907).';
COMMENT ON COLUMN undone_merge_decision.dismissed_by IS 'The operator who dismissed them. Our own design (#8907).';
COMMENT ON COLUMN undone_merge_decision.dismissed_said_by IS 'Who decided to dismiss them, by name and role; NULL for an undone merge. Our own design (#8907).';
COMMENT ON COLUMN undone_merge_decision.dismissed_reason IS 'Why they were dismissed; NULL once an erasure took it out. Our own design (#8907).';
