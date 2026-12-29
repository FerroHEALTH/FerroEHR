-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: a version never names an image that was collected beside its commit (#8703).
--
-- An image is stored once under the digest of its bytes, so a commit can find
-- the image of another record in the object store and upload nothing, while the
-- erasure of that record deletes it. The collector and a commit meet here: the
-- collector takes the lock of the URI alone, looks for a version that names it
-- and notes it in blob_collected before the object store is asked to delete it;
-- a row of blob_ref takes the same lock shared and is refused while the note
-- stands. An upload that began after the image was gone lifts the note.
--
-- The object store is never waited for under the lock. A note whose deletion has
-- no known end holds for ten minutes, longer than a request to the store takes,
-- and none is kept for more than a day: the digest is of an erased person's
-- image (GDPR Art. 5(1)(e)). No openEHR spec governs where an image is kept:
-- our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE blob_collected (
    uri  text NOT NULL,
    -- One collection, so an upload lifts the note it read and no later one.
    id   uuid NOT NULL DEFAULT gen_random_uuid(),
    at   timestamptz NOT NULL DEFAULT clock_timestamp(),
    -- Whether the object store has answered that the image is deleted.
    gone boolean NOT NULL DEFAULT false,
    CONSTRAINT pk_blob_collected PRIMARY KEY (uri)
);
COMMENT ON TABLE blob_collected IS 'The externalized images the collector takes out of the object store, by URI, for a day at most: no version may name one until it is uploaded again. Our own design (#8703).';

-- VOLATILE, so each statement of the body reads what was committed before the
-- lock was granted (PostgreSQL 18, "Function Volatility Categories").
CREATE FUNCTION collect_blob(named text) RETURNS uuid
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
DECLARE
    note uuid;
BEGIN
    PERFORM pg_advisory_xact_lock(hashtext('clinical.blob_ref'), hashtext(named));
    DELETE FROM blob_collected WHERE at < clock_timestamp() - interval '1 day';
    IF EXISTS (SELECT FROM blob_ref r WHERE r.uri = named)
       OR EXISTS (SELECT FROM blob_collected c WHERE c.uri = named AND NOT c.gone
                     AND c.at > clock_timestamp() - interval '10 minutes') THEN
        RETURN NULL;
    END IF;
    INSERT INTO blob_collected AS c (uri) VALUES (named)
    ON CONFLICT (uri) DO UPDATE
        SET id = gen_random_uuid(), at = clock_timestamp(), gone = false
    RETURNING c.id INTO note;
    RETURN note;
END;
$$;
REVOKE ALL ON FUNCTION collect_blob(text) FROM PUBLIC;
COMMENT ON FUNCTION collect_blob(text) IS 'Notes an image as collected and answers the note, so the caller may delete it; NULL while a version of this domain names it or another collection of it runs. Our own design (#8703).';

CREATE FUNCTION blob_ref_holds() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    PERFORM pg_advisory_xact_lock_shared(hashtext('clinical.blob_ref'), hashtext(NEW.uri));
    IF EXISTS (SELECT FROM blob_collected c WHERE c.uri = NEW.uri
                  AND (c.gone OR c.at > clock_timestamp() - interval '10 minutes')) THEN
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
        GRANT EXECUTE ON FUNCTION collect_blob(text) TO ferroehr_clinical;
    END IF;
END
$$;
