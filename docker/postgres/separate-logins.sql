-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- Gives a FerroEHR database its four logins, and moves a database that ran on
-- a single login to them. No specification governs database roles: our own
-- design (GDPR Art. 4(5) and Art. 32(1),
-- https://eur-lex.europa.eu/eli/reg/2016/679/oj).
--
--   ferroehr_migrator   owns the schemas and applies the migrations
--   ferroehr_clinical   serves the clinical record
--   ferroehr_party      serves the identities
--   ferroehr_verifier   reads which migrations ran
--
-- Whoever runs this owns the database afterwards. The login that owned the
-- schemas before hands them over and is dropped. PostgreSQL refuses to drop it
-- while it owns something in another database, and then nothing here is changed.
--
-- Run it as a superuser, connected to the FerroEHR database, while no FerroEHR
-- server runs. It works on an empty database too, and a second run changes
-- nothing. Each login then needs a password (`\password ferroehr_migrator` in
-- psql).

\set ON_ERROR_STOP on
BEGIN;

DO $$
DECLARE
    group_role text;
    previous   name;
    granted    record;
BEGIN
    FOREACH group_role IN ARRAY ARRAY['ferroehr_migrator', 'ferroehr_clinical', 'ferroehr_party',
        'ferroehr_clinical_reader', 'ferroehr_party_reader', 'ferroehr_verifier']
    LOOP
        IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = group_role) THEN
            EXECUTE format('CREATE ROLE %I NOLOGIN NOINHERIT', group_role);
        END IF;
    END LOOP;

    FOR previous IN
        SELECT DISTINCT pg_get_userbyid(nspowner)
        FROM pg_namespace
        WHERE nspname IN ('ext', 'clinical', 'party', 'audit', 'clinical_door', 'party_door')
          AND pg_get_userbyid(nspowner) <> 'ferroehr_migrator'
    LOOP
        -- NOTE: PostgreSQL 19, ALTER DEFAULT PRIVILEGES: they belong to the role that makes the
        -- object, and REASSIGN OWNED leaves them behind, so the migrator gets its own.
        FOR granted IN
            SELECT n.nspname, a.privilege_type, g.rolname,
                   CASE d.defaclobjtype WHEN 'r' THEN 'TABLES' WHEN 'S' THEN 'SEQUENCES'
                                        WHEN 'f' THEN 'FUNCTIONS' WHEN 'T' THEN 'TYPES' END AS objects
            FROM pg_default_acl d
            JOIN pg_namespace n ON n.oid = d.defaclnamespace
            CROSS JOIN LATERAL aclexplode(d.defaclacl) a
            JOIN pg_roles g ON g.oid = a.grantee
            WHERE pg_get_userbyid(d.defaclrole) = previous
              AND g.rolname <> previous
        LOOP
            EXECUTE format('ALTER DEFAULT PRIVILEGES FOR ROLE ferroehr_migrator IN SCHEMA %I GRANT %s ON %s TO %I',
                granted.nspname, granted.privilege_type, granted.objects, granted.rolname);
        END LOOP;
        EXECUTE format('REASSIGN OWNED BY %I TO ferroehr_migrator', previous);
        IF previous <> session_user THEN
            EXECUTE format('DROP OWNED BY %I', previous);
            EXECUTE format('DROP ROLE %I', previous);
        END IF;
    END LOOP;

    EXECUTE format('ALTER DATABASE %I OWNER TO %I', current_database(), session_user);
    EXECUTE format('GRANT CREATE ON DATABASE %I TO ferroehr_migrator', current_database());
END $$;

ALTER ROLE ferroehr_migrator LOGIN;
ALTER ROLE ferroehr_clinical LOGIN;
ALTER ROLE ferroehr_party LOGIN;
ALTER ROLE ferroehr_verifier LOGIN;

COMMIT;
