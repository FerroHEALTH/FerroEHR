-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the identity feed and the PERSON of a patient with a sign-in (#8867).
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

ALTER TABLE binding_patient_identifier
    -- Whether a sign-in's selector holds the identifier's type at this path. NULL for a row
    -- an earlier release derived, until the next start of a replica says so.
    ADD COLUMN sign_in boolean;
CREATE INDEX ix_binding_patient_identifier_sign_in_unsaid
    ON binding_patient_identifier (holder_id) WHERE sign_in IS NULL;
COMMENT ON COLUMN binding_patient_identifier.sign_in IS 'Whether the identifier is of a sign-in: its type is that of the binding key, the userName or the externalId at the patient identifier path. The identity feed neither reads nor writes such a one. Our own design (#8867).';

ALTER TABLE pmir_message
    -- What the apply left out, by kind, never with a value.
    ADD COLUMN left_out text[] NOT NULL DEFAULT '{}',
    ADD CONSTRAINT ck_pmir_message_left_out
        CHECK (left_out <@ ARRAY['sign-in', 'policy-party', 'pseudonym']);
COMMENT ON COLUMN pmir_message.left_out IS 'The kinds of what the message says that the feed may not write, while the rest is applied: a number with the type of a sign-in, a policy party, a pseudonym. Our own design (#8867).';
