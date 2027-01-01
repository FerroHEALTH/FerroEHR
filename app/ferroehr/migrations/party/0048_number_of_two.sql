-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a number the Patient Identity Registry states for two patients at once (#8857).
--
-- The number stays with the PERSON that carries it. Each other patient the Registry
-- states it for is kept here, with or without a PERSON, until the Registry states it for one
-- of them alone.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

CREATE TABLE pmir_number_claim (
    id              uuid PRIMARY KEY,
    -- The number, as the Registry states it, and the DV_IDENTIFIER type of its domain.
    issuer          text NOT NULL,
    value           text NOT NULL,
    identifier_type text NOT NULL,
    -- The Registry's Patient.id of the patient whose PERSON does not carry it.
    pix_id          text NOT NULL,
    -- Since when the store knows that it is stated for more than one.
    since           timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX uq_pmir_number_claim ON pmir_number_claim (issuer, value, pix_id);
CREATE INDEX ix_pmir_number_claim_patient ON pmir_number_claim (pix_id);
COMMENT ON TABLE pmir_number_claim IS 'The patients the Patient Identity Registry states a number for that another PERSON carries; no specification governs it, our own design (#8857).';

-- A patient whose PERSON was erased keeps no number here.
CREATE FUNCTION pmir_number_claim_forgotten() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    DELETE FROM pmir_number_claim WHERE pix_id = NEW.pix_id;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION pmir_number_claim_forgotten() IS 'Keeps no number of a patient whose PERSON was erased in the register of the identity feed. Our own design (#8857).';
CREATE TRIGGER pmir_number_claim_forgotten AFTER INSERT OR UPDATE ON pmir_identity
    FOR EACH ROW WHEN (NEW.erased_at IS NOT NULL AND NEW.person_id IS NULL)
    EXECUTE FUNCTION pmir_number_claim_forgotten();
-- PUBLIC holds EXECUTE by default, which would reach across the domains.
REVOKE ALL ON FUNCTION pmir_number_claim_forgotten() FROM PUBLIC;

-- An earlier release refused such a message whole. Each one is applied once more, as the
-- Registry states its patients then. One that a later applied message about a patient of
-- it has overtaken stays refused, as `ferroehr pmir retry` refuses it.
UPDATE pmir_message
   SET state = 'received', reason = NULL, leased_by = NULL, leased_until = NULL
 WHERE state = 'refused' AND reason = 'contested'
   AND NOT EXISTS (SELECT FROM pmir_message later WHERE later.state = 'applied'
        AND later.sequence > pmir_message.sequence AND later.identities && pmir_message.identities);

DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE pmir_number_claim TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the grants of the numbers of two patients (roles absent: see the role block NOTICE of ext)';
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party_reader') THEN
        GRANT SELECT ON TABLE pmir_number_claim TO ferroehr_party_reader;
    END IF;
END $do$;
