-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- A record of which nobody can tell whose it is, once its documents are moved (#8847).
-- The Registry says "neither" again with every message about one of the two patients, so
-- the question stays and says who ended it here.

ALTER TABLE pmir_question
    ADD COLUMN emptied_at     timestamptz,
    ADD COLUMN emptied_by     text,
    ADD COLUMN emptied_reason text,
    ADD CONSTRAINT ck_pmir_question_emptied CHECK (
        (emptied_at IS NULL AND emptied_by IS NULL AND emptied_reason IS NULL)
        OR (state = 'nobody' AND emptied_at IS NOT NULL AND emptied_by IS NOT NULL
            AND emptied_reason IS NOT NULL));
COMMENT ON COLUMN pmir_question.emptied_at IS 'When an operator said that the documents of a record nobody can place are moved; NULL while they are not. Our own design (#8847).';
