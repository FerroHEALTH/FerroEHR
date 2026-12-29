-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: a party statement reads the policy and definition revisions from a
-- view (#8562).
--
-- clinical_door.policy_revisions() runs as its owner, and PostgreSQL never
-- inlines such a function, so each statement that called it ran a second one
-- nested in it. The planner expands a view into the statement that reads it.
--
-- The view reads its two tables with the rights of its owner (CREATE VIEW,
-- "Notes"), so a party role needs SELECT on the view and nothing on a table of
-- the clinical schema. It names the tables themselves: clinical.request_revisions
-- is a security_invoker view, which checks the caller's rights inside another
-- view too. It shows what the function returns, one row of two counters.
--
-- The function stays for a replica of the release before, which calls it in a
-- rolling upgrade.
--
-- No openEHR spec governs the confirmation: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE OR REPLACE VIEW clinical_door.policy_revisions WITH (security_invoker = false) AS
SELECT (SELECT p.revision FROM clinical.policy_revision p WHERE p.singleton) AS policy,
       (SELECT d.revision FROM clinical.definition_revision d WHERE d.singleton) AS definitions;
COMMENT ON VIEW clinical_door.policy_revisions IS 'The policy and definition revisions, one row, read with the rights of the owner: the only clinical facts a party statement reads. Our own design (#8562).';
REVOKE ALL ON clinical_door.policy_revisions FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT SELECT ON clinical_door.policy_revisions TO ferroehr_party, ferroehr_party_reader;
    ELSE
        RAISE NOTICE 'skipping the clinical door grants (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
