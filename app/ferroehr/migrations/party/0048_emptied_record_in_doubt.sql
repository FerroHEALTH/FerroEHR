-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- How a person ends a question here (#8847). `emptied_*`: the documents of a record of which
-- nobody can tell whose it is are moved. The Registry says "neither" again with every message
-- about one of the two patients, so the question stays and says who ended it. `answered_*`: a
-- Registry that asked nothing never answers, so an operator did.

ALTER TABLE pmir_question
    ADD COLUMN emptied_at      timestamptz,
    ADD COLUMN emptied_by      text,
    ADD COLUMN emptied_reason  text,
    ADD COLUMN answered_by     text,
    ADD COLUMN answered_reason text,
    ADD CONSTRAINT ck_pmir_question_answered CHECK (
        (answered_by IS NULL AND answered_reason IS NULL)
        OR (answered_by IS NOT NULL AND answered_reason IS NOT NULL
            AND NOT stated AND state <> 'open')),
    ADD CONSTRAINT ck_pmir_question_emptied CHECK (
        (emptied_at IS NULL AND emptied_by IS NULL AND emptied_reason IS NULL)
        OR (state = 'nobody' AND emptied_at IS NOT NULL AND emptied_by IS NOT NULL
            AND emptied_reason IS NOT NULL));
COMMENT ON COLUMN pmir_question.emptied_at IS 'When an operator said that the documents of a record nobody can place are moved; NULL while they are not. Our own design (#8847).';
COMMENT ON COLUMN pmir_question.answered_by IS 'The operator who answered here whose the pseudonym is, where the Registry asked nothing; NULL while the Registry or nobody answered. Our own design (#8847).';
