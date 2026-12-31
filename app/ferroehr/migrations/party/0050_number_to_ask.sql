-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: whose the numbers of a patient are still to be asked at the Registry (#8863).
--
-- The Registry can have stated a number for a patient without a PERSON before another
-- one's PERSON got it. Nothing is kept of the first, so the Registry is asked who else has
-- the number. The time stands on the row of the patient who has the PERSON.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

ALTER TABLE pmir_identity ADD COLUMN numbers_to_ask_since timestamptz;
COMMENT ON COLUMN pmir_identity.numbers_to_ask_since IS 'Since when the Registry is still to be asked who else has the numbers of the PERSON of the identity; NULL once it answered. Our own design (#8863).';
CREATE INDEX ix_pmir_identity_to_ask ON pmir_identity (numbers_to_ask_since, pix_id)
    WHERE numbers_to_ask_since IS NOT NULL;

-- An earlier release asked about none.
UPDATE pmir_identity SET numbers_to_ask_since = now()
 WHERE person_id IS NOT NULL AND merged_into IS NULL;
