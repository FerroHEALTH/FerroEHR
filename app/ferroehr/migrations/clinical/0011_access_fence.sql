-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the access fences (#6851, #6854).
--
-- One row per party whose access changed: the keyed digest of the party id
-- (HMAC-SHA256 truncated to 16 bytes), whose key only the party database
-- holds, and the party store's fence revision it was raised to. A guarded clinical commit reads the rows of the
-- parties its decision read, and of the sentinel (16 zero bytes), at its own
-- snapshot, and writes nothing when one is above the fence revision its
-- decision rested on. The party domain raises a fence through
-- clinical_door.raise_fences where it shares this database, and the service
-- copies it here otherwise.
--
-- No openEHR spec governs the copies or their fences: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE access_fence (
    key      bytea PRIMARY KEY CHECK (length(key) = 16),
    revision bigint NOT NULL
);
COMMENT ON TABLE access_fence IS 'The access fence of each party, by the keyed digest of its id, at the party store''s fence revision; 16 zero bytes is the sentinel every commit checks. Our own design (#6851).';

-- The door's write: each digest raised to its revision, never lowered.
CREATE OR REPLACE FUNCTION clinical_door.raise_fences(keys bytea[], revision bigint)
RETURNS void
LANGUAGE sql VOLATILE SECURITY DEFINER
SET search_path = clinical, pg_catalog
AS $$
    INSERT INTO clinical.access_fence (key, revision)
    SELECT DISTINCT k, raise_fences.revision FROM unnest(keys) k
    ON CONFLICT (key) DO UPDATE
       SET revision = GREATEST(clinical.access_fence.revision, EXCLUDED.revision)
$$;
COMMENT ON FUNCTION clinical_door.raise_fences(bytea[], bigint) IS 'Raises the access fence of each digest to the revision, never lowering one: the one clinical write a party commit makes, where the domains share a database. Our own design (#6851).';
REVOKE ALL ON FUNCTION clinical_door.raise_fences(bytea[], bigint) FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION clinical_door.raise_fences(bytea[], bigint) TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the access fence door grant (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
