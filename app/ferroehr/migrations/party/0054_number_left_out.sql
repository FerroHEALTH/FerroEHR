-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the numbers of a patient whose merge waits that the survivor is stated without (#8878).
--
-- The Registry may state the survivor without the numbers of the merged patient, and it may
-- withdraw one later. The message reads the same, so the Registry is asked who has the number,
-- and until it answers the number finds nobody. One that came off the PERSON keeps its row: when
-- the Registry states it again before the merge is decided, it goes back there. Each row goes
-- with what waits.
--
-- No specification governs it: our own design. PMIR 1.6.0 §2:3.93.4.1.2.4 and its Merged Patient
-- Profile constrain the merged Patient's active and link, and say nothing of the numbers of either.
--
-- Runs with search_path = party, ext, public.

CREATE TABLE pmir_left_out_number (
    -- The merge that waits, and a number of its merged patient. The Registry is asked while
    -- their PERSON carries it.
    waiting_id      uuid NOT NULL REFERENCES pmir_waiting (id) ON UPDATE CASCADE ON DELETE CASCADE,
    issuer          text NOT NULL,
    value           text NOT NULL,
    -- The DV_IDENTIFIER type it goes back with.
    identifier_type text NOT NULL,
    since           timestamptz NOT NULL DEFAULT now(),
    -- How often the Registry was asked, when it is asked next, and whether it was silent.
    asked           integer NOT NULL DEFAULT 0,
    ask_at          timestamptz NOT NULL DEFAULT now(),
    silent          boolean NOT NULL DEFAULT false,
    -- The Registry gives the number to somebody else or to nobody.
    withdrawn       boolean NOT NULL DEFAULT false,
    PRIMARY KEY (issuer, value, waiting_id)
);
CREATE INDEX ix_pmir_left_out_number_waiting ON pmir_left_out_number (waiting_id);
CREATE INDEX ix_pmir_left_out_number_ask ON pmir_left_out_number (ask_at);
COMMENT ON TABLE pmir_left_out_number IS 'The numbers of a patient whose merge waits for an administrator that the Patient Identity Registry states the survivor without. Each finds nobody until the Registry says whose it is, and goes back to the patient when it is stated again. Our own design (#8878).';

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
