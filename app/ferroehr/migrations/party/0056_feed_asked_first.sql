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
