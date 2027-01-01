-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the PERSONs no patient number finds until the Registry was asked (#8881).
--
-- While a store holds no patient identifier row of a PERSON, what the identity feed takes
-- away from the patient stays in the body of the PERSON. A refill that writes the rows
-- again cannot tell such a number from the others, so it closes them all, in its own
-- transaction, and the Registry is asked who has each.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- A changed patient mapping leaves a PERSON without a row as well, and nothing is lost then, so
-- the mapping the store last had every row for is recorded beside them.
--
-- Runs with search_path = party, ext, public.

CREATE TABLE binding_patient_mapping (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    digest    text NOT NULL,
    whole_at  timestamptz NOT NULL DEFAULT now()
);
COMMENT ON TABLE binding_patient_mapping IS 'The digest of the patient template, its identifier path and the types of a sign-in under which every PERSON with a patient number last had its row; no row while that was never seen. Our own design (#8881).';

CREATE TABLE pmir_closed_number (
    person_id uuid PRIMARY KEY,
    since     timestamptz NOT NULL DEFAULT now(),
    -- When the Registry was asked last, and what came of it.
    asked_at  timestamptz,
    answer    text,
    -- How many answers of it left them closed, so each next one is asked for later.
    answers   integer NOT NULL DEFAULT 0,
    -- Who opened them by hand, when and why. The row stays as the record of it.
    opened_at timestamptz,
    opened_by text,
    reason    text,
    CONSTRAINT ck_pmir_closed_number_answer
        CHECK ((asked_at IS NULL) = (answer IS NULL)
               AND answer IN ('no-answer', 'another-patient', 'not-the-patient', 'the-patient')),
    CONSTRAINT ck_pmir_closed_number_opened
        CHECK ((opened_at IS NULL) = (opened_by IS NULL)
               AND (opened_at IS NULL) = (reason IS NULL))
);
CREATE INDEX ix_pmir_closed_number_to_ask ON pmir_closed_number (asked_at NULLS FIRST, person_id)
    WHERE opened_at IS NULL;
COMMENT ON TABLE pmir_closed_number IS 'The PERSONs no patient number finds since a refill wrote their rows again, until the Patient Identity Registry says that the numbers are theirs or an operator does. Our own design (#8881).';
COMMENT ON COLUMN pmir_closed_number.answer IS 'What the Registry said: no-answer, none that reads; another-patient, it gives one of the numbers to somebody else; not-the-patient, it gives one of them to nobody while the PERSON is a patient of its; the-patient, the numbers are theirs, kept where an operator asked. NULL on a PERSON an operator opened: no Registry was there to ask. Our own design (#8881).';

DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE pmir_closed_number, binding_patient_mapping
            TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the grants of the closed numbers (roles absent: see the role block NOTICE of ext)';
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party_reader') THEN
        GRANT SELECT ON TABLE pmir_closed_number, binding_patient_mapping TO ferroehr_party_reader;
    END IF;
END $do$;
