-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the door a dump left out is opened again (#8366).
--
-- The schema party_door holds one function and no data. The dump commands of
-- 6.0.0-rc16 and earlier named the schema party and not its door, so a
-- database restored from such a dump holds every row and lacks the door, while
-- its bookkeeping counts 0009 and 0016 as applied. This file opens the door as
-- 0009, 0010 and 0016 left it; over a store that has it, nothing changes.
--
-- No openEHR spec governs the confirmation: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE SCHEMA IF NOT EXISTS party_door;
COMMENT ON SCHEMA party_door IS 'The one function of the party domain the clinical roles may run: the party store''s revisions. Our own design (#6320).';
REVOKE ALL ON SCHEMA party_door FROM PUBLIC;

CREATE OR REPLACE FUNCTION party_door.party_revisions(held pg_snapshot)
RETURNS TABLE (grants bigint, facts_behind boolean, bindings bigint)
LANGUAGE sql STABLE SECURITY DEFINER
SET search_path = party, pg_catalog
AS $$
    SELECT party.binding_grant_newest(), party.facts_behind(held), party.binding_newest()
$$;
COMMENT ON FUNCTION party_door.party_revisions(pg_snapshot) IS 'The transaction of the newest grant stamp, whether a caller facts stamp exists that the snapshot held did not see, and the transaction of the newest binding stamp, the only party facts a clinical statement reads. Our own design (#6320, #6074, #6875, #6973).';
REVOKE ALL ON FUNCTION party_door.party_revisions(pg_snapshot) FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT USAGE ON SCHEMA party_door TO ferroehr_party, ferroehr_party_reader;
        GRANT EXECUTE ON FUNCTION party_door.party_revisions(held pg_snapshot)
            TO ferroehr_party, ferroehr_party_reader;
        IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
            GRANT USAGE ON SCHEMA party_door TO ferroehr_clinical, ferroehr_clinical_reader;
            GRANT EXECUTE ON FUNCTION party_door.party_revisions(held pg_snapshot)
                TO ferroehr_clinical, ferroehr_clinical_reader;
        END IF;
    ELSE
        RAISE NOTICE 'skipping the party door grants (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
