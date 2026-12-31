-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: how a person ends a question here (#8847). A Registry that asked nothing never
-- answers, so a person does, and takes the answer back when it was wrong. Of a record nobody
-- can place a person says that its documents are moved. The Registry says "neither" again
-- with every message about one of the two patients, so the question stays.
--
-- No openEHR spec governs it: our own design.
--
-- Runs with search_path = party, ext, public.

ALTER TABLE pmir_question
    -- 'given' while a person's answer stands, 'withdrawn' once it was taken back.
    ADD COLUMN answer  text,
    ADD COLUMN emptied boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT ck_pmir_question_answer CHECK (answer IS NULL
        OR (answer = 'given' AND NOT stated AND state <> 'open')
        OR (answer = 'withdrawn' AND NOT stated AND state = 'open')),
    ADD CONSTRAINT ck_pmir_question_emptied CHECK (NOT emptied OR state = 'nobody');
COMMENT ON COLUMN pmir_question.answer IS 'Whether a person answered here whose the pseudonym is, where the Registry asked nothing, or took that answer back; NULL while the Registry or nobody answered. Our own design (#8847).';
COMMENT ON COLUMN pmir_question.emptied IS 'Whether a person said that the documents of a record nobody can place are moved. Our own design (#8847).';

-- What persons decided on a question. A row is added and never taken away, and it outlives
-- the question. An erasure takes out of it what can name the patient and nothing else.
CREATE TABLE pmir_question_decision (
    id         uuid PRIMARY KEY,
    -- The question, which can be gone.
    question   uuid NOT NULL,
    decision   text NOT NULL,
    -- The Registry's Patient.id an answer names; NULL for another decision, and once that
    -- patient is erased.
    patient    text,
    -- Who decided it, by name and role.
    decided_by text NOT NULL,
    -- Why; empty once a patient the question is about is erased.
    reason     text NOT NULL,
    -- The operator who carried it out.
    operator   text NOT NULL,
    decided_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT ck_pmir_question_decision CHECK (
        decision IN ('answer', 'nobody', 'withdraw', 'empty')
        AND (patient IS NULL OR decision = 'answer'))
);
CREATE INDEX ix_pmir_question_decision_question ON pmir_question_decision (question);
COMMENT ON TABLE pmir_question_decision IS 'What persons decided on a pseudonym in question, with who, why and when; no specification governs it, our own design (#8847).';

-- As before, and out of the decisions what can name the patient.
CREATE OR REPLACE FUNCTION pmir_identity_forgotten() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    NEW.announced := '[]';
    UPDATE pmir_question_decision d SET patient = NULLIF(d.patient, NEW.pix_id), reason = ''
     WHERE d.patient = NEW.pix_id
        OR d.question IN (SELECT q.id FROM pmir_question q WHERE q.patients @> ARRAY[NEW.pix_id]);
    UPDATE pmir_question SET patients = array_remove(patients, NEW.pix_id),
                             without = array_remove(without, NEW.pix_id)
     WHERE patients @> ARRAY[NEW.pix_id] AND state = 'decided'
       AND (holder_pix <> NEW.pix_id OR NEW.pix_id = ANY (without));
    RETURN NEW;
END;
$$;

DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT SELECT, INSERT, UPDATE (patient, reason) ON TABLE pmir_question_decision
            TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the grants of the decisions on a pseudonym (roles absent: see the role block NOTICE of ext)';
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party_reader') THEN
        GRANT SELECT ON TABLE pmir_question_decision TO ferroehr_party_reader;
    END IF;
END $do$;
