-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the numbers of a patient whose merge waits that the survivor is stated without (#8878).
--
-- The Registry may leave out the numbers of a merged patient at the merge, and it may withdraw
-- one later. The message reads the same, so the Registry is asked who has the number, and until
-- it answers the number finds nobody. The row goes with the answer, or with the wait.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.2.4, §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

CREATE TABLE pmir_left_out_number (
    -- The PERSON of the patient who waits, and their number.
    person_id uuid NOT NULL,
    issuer    text NOT NULL,
    value     text NOT NULL,
    since     timestamptz NOT NULL DEFAULT now(),
    -- How often the Registry was asked, and when it is asked next.
    asked     integer NOT NULL DEFAULT 0,
    ask_at    timestamptz NOT NULL DEFAULT now(),
    -- The Registry gives the number to somebody else or to nobody.
    withdrawn boolean NOT NULL DEFAULT false,
    PRIMARY KEY (person_id, issuer, value)
);
CREATE INDEX ix_pmir_left_out_number_ask ON pmir_left_out_number (ask_at);
COMMENT ON TABLE pmir_left_out_number IS 'The numbers of a patient whose merge waits for an administrator that the Patient Identity Registry states the survivor without. Each finds nobody until the Registry says whose it is. Our own design (#8878).';

DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE pmir_left_out_number TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the grants of the left out numbers (roles absent: see the role block NOTICE of ext)';
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party_reader') THEN
        GRANT SELECT ON TABLE pmir_left_out_number TO ferroehr_party_reader;
    END IF;
END $do$;
