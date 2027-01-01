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

-- What waits for an administrator: a merge, or a pseudonym a PERSON does not declare yet,
-- where a PERSON of it has a sign-in or a representation. The message that said it is
-- applied without it, and nothing of it has moved.
CREATE TABLE pmir_waiting (
    id              uuid PRIMARY KEY,
    -- The Registry's Patient.id of the merged patient, or of the one with the pseudonym,
    -- and their PERSON.
    pix_id          text NOT NULL,
    person_id       uuid NOT NULL,
    -- A merge: the patient it names as the survivor, and theirs.
    survivor_pix    text,
    survivor_person uuid,
    -- A pseudonym: its domain and value.
    namespace       text,
    value           text,
    -- The message that said it, and since when it waits.
    message_id      text NOT NULL REFERENCES pmir_message (message_id),
    since           timestamptz NOT NULL DEFAULT now(),
    -- What the digest an approval gives back is keyed with. It is printed nowhere, since a
    -- number could be guessed from a digest without it.
    seal            uuid NOT NULL DEFAULT gen_random_uuid(),
    CONSTRAINT ck_pmir_waiting_kind
        CHECK ((survivor_pix IS NULL) = (survivor_person IS NULL)
               AND (namespace IS NULL) = (value IS NULL)
               AND (survivor_pix IS NULL) <> (value IS NULL))
);
CREATE UNIQUE INDEX uq_pmir_waiting_merge ON pmir_waiting (pix_id) WHERE survivor_pix IS NOT NULL;
CREATE UNIQUE INDEX uq_pmir_waiting_pseudonym ON pmir_waiting (pix_id, namespace, lower(value))
    WHERE value IS NOT NULL;
CREATE INDEX ix_pmir_waiting_survivor ON pmir_waiting (survivor_pix) WHERE survivor_pix IS NOT NULL;
CREATE INDEX ix_pmir_waiting_message ON pmir_waiting (message_id);
COMMENT ON TABLE pmir_waiting IS 'The merges and pseudonyms of the identity feed that wait for an administrator, because a PERSON of theirs has a sign-in or a representation. Our own design (#8867).';

ALTER TABLE pmir_message
    DROP CONSTRAINT ck_pmir_message_origin,
    ADD CONSTRAINT ck_pmir_message_origin CHECK (origin IN ('feed', 'read-back', 'approval')),
    -- The pmir_waiting row an administrator approved, whom decided_by names.
    ADD COLUMN approves uuid,
    -- The digest of what they were shown of it.
    ADD COLUMN approved_digest text,
    ADD CONSTRAINT ck_pmir_message_approves
        CHECK ((origin = 'approval') = (approves IS NOT NULL)
               AND (approves IS NULL) = (approved_digest IS NULL)
               AND (approves IS NULL OR decided_by IS NOT NULL));
COMMENT ON COLUMN pmir_message.origin IS 'feed for an ITI-93 message, read-back for a state read from the Registry (ITI-78) that differed from the store, approval for what an administrator approved.';
COMMENT ON COLUMN pmir_message.approved_digest IS 'The digest of what the administrator was shown of the pmir_waiting row: the approval applies while it is the same. Our own design (#8867).';
COMMENT ON COLUMN pmir_message.approves IS 'The pmir_waiting row an administrator approved: decided_by names them and received_at is when. Our own design (#8867).';

-- A patient whose PERSON was erased waits for nothing here.
CREATE FUNCTION pmir_waiting_forgotten() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    DELETE FROM pmir_waiting WHERE NEW.pix_id IN (pix_id, survivor_pix);
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION pmir_waiting_forgotten() IS 'Keeps nothing that waits for a patient whose PERSON was erased in the register of the identity feed. Our own design (#8867).';
CREATE TRIGGER pmir_waiting_forgotten AFTER INSERT OR UPDATE ON pmir_identity
    FOR EACH ROW WHEN (NEW.erased_at IS NOT NULL AND NEW.person_id IS NULL)
    EXECUTE FUNCTION pmir_waiting_forgotten();
-- PUBLIC holds EXECUTE by default, which would reach across the domains.
REVOKE ALL ON FUNCTION pmir_waiting_forgotten() FROM PUBLIC;

DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE pmir_waiting TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the grants of what waits for an administrator (roles absent: see the role block NOTICE of ext)';
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party_reader') THEN
        GRANT SELECT ON TABLE pmir_waiting TO ferroehr_party_reader;
    END IF;
END $do$;
