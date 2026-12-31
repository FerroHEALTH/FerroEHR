-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the journal of withdrawals names a patient of the identity feed whose PERSON
-- was erased, so a restore of a backup from before the PERSON was made does not let the
-- feed make it again (#8696, GDPR Art. 17).
--
-- The journal holds a digest of the Registry's id and never the id. A replay writes it
-- into party_deletion as it does each erased party the backup lacks, and the feed looks
-- for it there before it makes a PERSON for a patient it does not know.
--
-- No openEHR spec governs a restore or the register: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE FUNCTION pmir_identity_digest(p_pix text) RETURNS uuid
    LANGUAGE sql IMMUTABLE STRICT
    SET search_path = pg_catalog
    AS $$ SELECT encode(substring(sha256(convert_to(p_pix, 'UTF8')) FOR 16), 'hex')::uuid $$;
COMMENT ON FUNCTION pmir_identity_digest(text) IS 'The first 16 bytes of the SHA-256 of an id of the Registry, by which the journal of withdrawals and party_deletion name an erased patient. Our own design (#8696).';

CREATE FUNCTION pmir_identity_erased() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    -- A later message about them leaves the mark as it is.
    IF TG_OP = 'UPDATE' AND OLD.erased_at IS NOT DISTINCT FROM NEW.erased_at THEN
        RETURN NULL;
    END IF;
    INSERT INTO withdrawal_note (object_id)
    SELECT pmir_identity_digest(NEW.pix_id) FROM withdrawal_head h WHERE h.kept;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION pmir_identity_erased() IS 'Notes in withdrawal_note, by its digest, a patient of the identity feed whose PERSON was erased. Our own design (#8696).';

-- PUBLIC holds EXECUTE by default, which would reach across the domains.
REVOKE ALL ON FUNCTION pmir_identity_digest(text), pmir_identity_erased() FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION pmir_identity_digest(text) TO ferroehr_party;
    END IF;
END
$$;

-- A replay marks a patient the backup holds without a PERSON by the digest of the journal.
CREATE INDEX ix_pmir_identity_digest ON pmir_identity (pmir_identity_digest(pix_id))
    WHERE person_id IS NULL;

CREATE TRIGGER pmir_identity_erased AFTER INSERT OR UPDATE OF erased_at ON pmir_identity
    FOR EACH ROW WHEN (NEW.erased_at IS NOT NULL)
    EXECUTE FUNCTION pmir_identity_erased();

-- The patients marked before this, for the journal: no line names them yet.
INSERT INTO withdrawal_note (object_id)
SELECT pmir_identity_digest(i.pix_id) FROM pmir_identity i
 WHERE i.erased_at IS NOT NULL AND (SELECT h.kept FROM withdrawal_head h);
