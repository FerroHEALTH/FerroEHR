-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: whose numbers are asked about first (#8879).
--
-- The upgrade marked every patient with a PERSON for the question who else has their numbers.
-- Those the feed marks are asked about before them, so nobody new waits for the upgrade's.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

ALTER TABLE pmir_identity ADD COLUMN numbers_to_ask_behind boolean NOT NULL DEFAULT false;
COMMENT ON COLUMN pmir_identity.numbers_to_ask_behind IS 'Whether the numbers of the identity are asked about after those the feed marked, because the upgrade marked it; no specification governs it, our own design (#8879).';

-- Whoever is marked here is one the upgrade marked, or one the feed marked beside them.
UPDATE pmir_identity SET numbers_to_ask_behind = true WHERE numbers_to_ask_since IS NOT NULL;

DROP INDEX ix_pmir_identity_to_ask;
CREATE INDEX ix_pmir_identity_to_ask
    ON pmir_identity (numbers_to_ask_behind, numbers_to_ask_since, pix_id)
    WHERE numbers_to_ask_since IS NOT NULL;

-- Why a patient waits for a number, also while another PERSON carries it: the Registry does not
-- know its domain.
ALTER TABLE pmir_number_claim
    DROP CONSTRAINT ck_pmir_number_claim_reason,
    ADD CONSTRAINT ck_pmir_number_claim_reason
        CHECK (reason IN ('registry-silent', 'patient-unknown', 'answer-unreadable',
                          'related-unanswered', 'read-back-refused', 'domain-unknown'));
COMMENT ON COLUMN pmir_number_claim.reason IS 'Why the Registry did not settle whether the patient has the number: it did not answer, it has the patient not in use, what it answered about them does not read, it stated nothing that reads of one they lead to, what it stated was refused here, or it does not know the domain. NULL before it was asked and once it answered. Our own design (#8863, #8879).';

-- An operator can end what a patient waits for whom the Registry answers that it has not in use.
ALTER TABLE pmir_message
    DROP CONSTRAINT ck_pmir_message_decision,
    ADD CONSTRAINT ck_pmir_message_decision
        CHECK ((state = 'settled') = (decision IS NOT NULL)
               AND (decision IS NULL OR decision IN ('discard', 'lift-splits', 'end-claims'))
               AND (decision IS NULL OR (decided_by IS NOT NULL AND decision_reason IS NOT NULL)));
COMMENT ON COLUMN pmir_message.decision IS 'The operator''s settlement of a refused message: discard keeps its splits, lift-splits removes them, end-claims ends what the patients wait for whom the Registry has not in use; our own design.';
