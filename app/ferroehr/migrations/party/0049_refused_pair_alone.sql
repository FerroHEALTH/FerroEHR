-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a refused message is taken apart by what ties its patients (#8865), and a
-- commit a concurrent one stopped is tried again (#8866).
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

ALTER TABLE pmir_message
    -- Which part of a message that was taken apart, 0 for the one that keeps its id. The
    -- parts share the place in the arrival order.
    ADD COLUMN part integer NOT NULL DEFAULT 0,
    -- How many commits of it another one stopped, and the SQLSTATE of the last.
    ADD COLUMN stopped integer NOT NULL DEFAULT 0,
    ADD COLUMN sqlstate text,
    DROP CONSTRAINT pmir_message_sequence_key,
    ADD CONSTRAINT uq_pmir_message_place UNIQUE (sequence, part);
COMMENT ON COLUMN pmir_message.part IS 'Which part of a message that was refused whole and taken apart by what ties its patients; the parts share the sequence. Our own design (#8865).';
COMMENT ON COLUMN pmir_message.stopped IS 'How many commits of the message a concurrent one stopped; sqlstate has the class of the last. Our own design (#8866).';

-- An earlier release refused a message whole for one of its patients. Each one is worked in
-- once more, and its reason stays until then: it marks a message the upgrade put back, whose
-- patients a later message may have overtaken. One without an answer of the Registry waits
-- for an operator, whose retry reads every tied patient back. So does the row FerroEHR
-- makes itself of two patients with one PERSON.
UPDATE pmir_message
   SET state = 'received', leased_by = NULL, leased_until = NULL
 WHERE state = 'refused' AND reason <> 'unanswered'
   AND message_id NOT LIKE 'shared-person-%';
