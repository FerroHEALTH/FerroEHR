-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the door a dump left out is opened again (#8366).
--
-- The schema clinical_door holds two functions and no data. The dump commands
-- of 6.0.0-rc16 and earlier named the schema clinical and not its door, so a
-- database restored from such a dump holds every row and lacks the door, while
-- its bookkeeping counts 0009 and 0011 as applied. This file opens the door as
-- 0009, 0010 and 0011 left it; over a store that has it, nothing changes.
--
-- No openEHR spec governs the confirmation or the fences: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE SCHEMA IF NOT EXISTS clinical_door;
COMMENT ON SCHEMA clinical_door IS 'The one function of the clinical domain the party roles may run: the policy and definition revisions. Our own design (#6320).';
REVOKE ALL ON SCHEMA clinical_door FROM PUBLIC;

CREATE OR REPLACE FUNCTION clinical_door.policy_revisions()
RETURNS TABLE (policy bigint, definitions bigint)
LANGUAGE sql STABLE SECURITY DEFINER
SET search_path = clinical, pg_catalog
AS $$
    SELECT r.policy, r.definitions FROM clinical.request_revisions r
$$;
COMMENT ON FUNCTION clinical_door.policy_revisions() IS 'The policy and definition revisions, the only clinical facts a party statement reads. Our own design (#6320).';
REVOKE ALL ON FUNCTION clinical_door.policy_revisions() FROM PUBLIC;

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
        GRANT USAGE ON SCHEMA clinical_door TO ferroehr_party, ferroehr_party_reader;
        GRANT EXECUTE ON FUNCTION clinical_door.policy_revisions()
            TO ferroehr_party, ferroehr_party_reader;
        GRANT EXECUTE ON FUNCTION clinical_door.raise_fences(bytea[], bigint[], xid8[], bigint, bigint)
            TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the clinical door grants (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
