-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the access fences (#6851, #6854).
--
-- One row per party whose access changed: the keyed digest of the party id
-- (HMAC-SHA256 truncated to 16 bytes), whose key only the party database
-- holds, the party's fence revision, the party transaction that raised it
-- last and the party store's epoch with its order. A guarded clinical write reads the rows
-- of the parties its decision read, and of the sentinel (16 zero bytes), at
-- its own snapshot, and writes nothing when the transaction of a fence of
-- its epoch is not visible in the party store snapshot its decision rested
-- on, or when the sentinel names another epoch than the one it decided in.
-- The party domain raises a fence through clinical_door.raise_fences where
-- it shares this database, and the service copies it here otherwise.
--
-- No openEHR spec governs the copies or their fences: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE access_fence (
    key      bytea PRIMARY KEY CHECK (length(key) = 16),
    revision bigint NOT NULL,
    xact     xid8 NOT NULL,
    epoch    bigint NOT NULL,
    epoch_order bigint NOT NULL
);
COMMENT ON TABLE access_fence IS 'The access fence of each party, by the keyed digest of its id: the party store''s revision of it, the party transaction that raised it last and the party store''s epoch with its order; 16 zero bytes is the sentinel every commit checks. Our own design (#6851).';

-- The door's write: each digest raised to its revision and transaction in
-- the epoch given, never lowered within an epoch; a fence of a later epoch
-- (a higher order) is never replaced by one of an earlier epoch.
CREATE OR REPLACE FUNCTION clinical_door.raise_fences(keys bytea[], revisions bigint[], xacts xid8[], epoch bigint, epoch_order bigint)
RETURNS void
LANGUAGE sql VOLATILE SECURITY DEFINER
SET search_path = pg_catalog, clinical
AS $$
    INSERT INTO clinical.access_fence AS f (key, revision, xact, epoch, epoch_order)
    SELECT DISTINCT ON (t.key) t.key, t.revision, t.xact, raise_fences.epoch, raise_fences.epoch_order
      FROM unnest(keys, revisions, xacts) AS t (key, revision, xact)
     ORDER BY t.key, t.revision DESC
    ON CONFLICT (key) DO UPDATE
       SET revision = EXCLUDED.revision, xact = EXCLUDED.xact, epoch = EXCLUDED.epoch,
           epoch_order = EXCLUDED.epoch_order
     WHERE EXCLUDED.epoch_order > f.epoch_order
        OR (EXCLUDED.epoch_order = f.epoch_order AND EXCLUDED.revision > f.revision)
$$;
COMMENT ON FUNCTION clinical_door.raise_fences(bytea[], bigint[], xid8[], bigint, bigint) IS 'Raises the access fence of each digest to its revision and transaction in the party store''s epoch, never lowering one within an epoch nor replacing one of a later epoch: the one clinical write a party change makes, where the domains share a database. Our own design (#6851).';
REVOKE ALL ON FUNCTION clinical_door.raise_fences(bytea[], bigint[], xid8[], bigint, bigint) FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION clinical_door.raise_fences(bytea[], bigint[], xid8[], bigint, bigint)
            TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the access fence door grant (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
