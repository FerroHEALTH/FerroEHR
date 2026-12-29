-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: a version never names an image that was collected beside its commit (#8703).
--
-- An image is stored once under the digest of its bytes, so a commit can find
-- the image of another record in the object store and upload nothing, while the
-- erasure of that record deletes it. An erasure writes the images it leaves
-- behind as wanted, in its own transaction, so they go though the server stops.
-- The collector then takes the lock of the URI alone, looks for a version that
-- names it and notes it before the object store is asked to delete it; a row of
-- blob_ref takes the same lock shared and is refused while the note stands,
-- however old it is. An upload that proved the image there lifts the note.
--
-- The collector never waits for a lock: an image a commit holds stays wanted.
-- The object store is not waited for under a lock. A deletion ends within ten
-- minutes of its note, so an older note is one whose end nobody recorded: the
-- server collects it again. It removes the note of a finished deletion after a
-- day: the digest is of an erased person's image (GDPR Art. 5(1)(e)). No openEHR
-- spec governs where an image is kept: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE blob_collected (
    uri   text NOT NULL,
    -- One collection, so an upload lifts the note it read and no later one.
    id    uuid NOT NULL DEFAULT gen_random_uuid(),
    at    timestamptz NOT NULL DEFAULT clock_timestamp(),
    -- wanted: to be collected, and refuses nothing; noted: the object store is
    -- asked to delete it; gone: the object store answered that it did.
    state text NOT NULL,
    CONSTRAINT pk_blob_collected PRIMARY KEY (uri),
    CONSTRAINT ck_blob_collected_state CHECK (state IN ('wanted', 'noted', 'gone'))
);
COMMENT ON TABLE blob_collected IS 'The externalized images to take out of the object store and those taken out, by URI, the latter removed after a day: no version may name one that is noted or gone until it is uploaded again. Our own design (#8703).';

-- VOLATILE, so each statement of the body reads what was committed before the
-- lock was granted (PostgreSQL 18, "Function Volatility Categories").
CREATE FUNCTION collect_blobs(named text[])
    RETURNS TABLE (blob text, note uuid, held boolean)
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
DECLARE
    standing uuid;
    running  boolean;
BEGIN
    FOR blob IN SELECT DISTINCT n FROM unnest(named) AS n ORDER BY n LOOP
        note := NULL;
        held := false;
        IF pg_try_advisory_xact_lock(hashtext('clinical.blob_ref'), hashtext(blob)) THEN
            SELECT c.id, c.state = 'noted' AND c.at > clock_timestamp() - interval '10 minutes'
              INTO standing, running FROM blob_collected c WHERE c.uri = blob;
            IF EXISTS (SELECT FROM blob_ref r WHERE r.uri = blob) THEN
                held := true;
                DELETE FROM blob_collected c WHERE c.uri = blob AND c.id = standing;
            ELSIF running IS NOT TRUE THEN
                INSERT INTO blob_collected AS c (uri, state) VALUES (blob, 'noted')
                ON CONFLICT (uri) DO UPDATE
                    SET id = gen_random_uuid(), at = clock_timestamp(), state = 'noted'
                RETURNING c.id INTO note;
            END IF;
        END IF;
        RETURN NEXT;
    END LOOP;
END;
$$;
REVOKE ALL ON FUNCTION collect_blobs(text[]) FROM PUBLIC;
COMMENT ON FUNCTION collect_blobs(text[]) IS 'Notes images as collected and answers each with its note, so the caller may delete it; without one while a version of this domain names it (held), or a commit or another collection of it runs. Our own design (#8703).';

CREATE FUNCTION blob_ref_holds() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    PERFORM pg_advisory_xact_lock_shared(hashtext('clinical.blob_ref'), hashtext(NEW.uri));
    IF EXISTS (SELECT FROM blob_collected c WHERE c.uri = NEW.uri AND c.state <> 'wanted') THEN
        RAISE EXCEPTION 'an image this version names was deleted beside its commit'
            USING ERRCODE = 'FE703';
    END IF;
    RETURN NEW;
END;
$$;
REVOKE ALL ON FUNCTION blob_ref_holds() FROM PUBLIC;
COMMENT ON FUNCTION blob_ref_holds() IS 'Refuses a version that names a collected image. Our own design (#8703).';

CREATE TRIGGER blob_ref_holds BEFORE INSERT ON blob_ref
    FOR EACH ROW EXECUTE FUNCTION blob_ref_holds();

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE blob_collected TO ferroehr_clinical;
        GRANT EXECUTE ON FUNCTION collect_blobs(text[]) TO ferroehr_clinical;
    END IF;
END
$$;
