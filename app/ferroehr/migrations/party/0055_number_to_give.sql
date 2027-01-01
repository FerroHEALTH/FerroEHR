-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: when the Registry is asked next about a patient left alone with a number (#8863).
--
-- Once nobody else has the number, the Registry is asked what it states of the patient who
-- waits for it. Without an answer that settles it the question comes back, each time after
-- twice as long, whichever replica asks. An operator reads why the patient waits.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

ALTER TABLE pmir_number_claim
    -- How often the Registry was asked without settling it, when it is asked next, and why the
    -- patient still waits.
    ADD COLUMN asked  integer NOT NULL DEFAULT 0,
    ADD COLUMN ask_at timestamptz NOT NULL DEFAULT now(),
    ADD COLUMN reason text,
    ADD CONSTRAINT ck_pmir_number_claim_reason
        CHECK (reason IN ('registry-silent', 'patient-unknown', 'read-back-refused'));
COMMENT ON COLUMN pmir_number_claim.reason IS 'Why the patient does not have the number yet although nobody else has it: the Registry did not answer, it stated nothing of the patient or of one they lead to, or what it stated was refused here. NULL before it was asked. Our own design (#8863).';
