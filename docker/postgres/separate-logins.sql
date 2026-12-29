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
-- schemas before hands them over and is dropped, unless it is a superuser.
--
-- It looks first, and refuses with the reason before it changes anything: when
-- a login would lack a right it needs, or when the old login owns something in
-- another database too. It is one transaction and looks again at the end, so a
-- store is moved whole or not at all.
--
-- Run it as a superuser, connected to the FerroEHR database, while no FerroEHR
-- server runs. On an empty database, its owner with CREATEROLE can run it too.
-- A second run changes nothing. Each login then needs a password
-- (`\password ferroehr_migrator` in psql).

\set ON_ERROR_STOP on
BEGIN;

-- What the logins lack to do their work in the schemas that are there, a line
-- each. The migrations grant these rights only to roles that exist when they
-- run, so a store made without the roles has none of them.
CREATE FUNCTION pg_temp.logins_lack() RETURNS SETOF text LANGUAGE sql STABLE AS $$
    WITH serves AS (
        SELECT l.login, r.oid AS role, n.nspname AS schema, n.oid AS namespace, n.nspowner AS owner
        FROM (VALUES
                ('ferroehr_clinical', 'ext'), ('ferroehr_clinical', 'clinical'),
                ('ferroehr_clinical', 'audit'), ('ferroehr_clinical', 'party_door'),
                ('ferroehr_party', 'ext'), ('ferroehr_party', 'party'),
                ('ferroehr_party', 'clinical_door'), ('ferroehr_party', 'party_door')
             ) AS l (login, schema)
        JOIN pg_namespace n ON n.nspname = l.schema
        LEFT JOIN pg_roles r ON r.rolname = l.login
        -- A schema the migrations have yet to fill gets its rights from them.
        WHERE EXISTS (SELECT FROM pg_class c
                      WHERE c.relnamespace = n.oid AND c.relname = '_sqlx_migrations')
           OR (l.schema IN ('clinical_door', 'party_door')
               AND EXISTS (SELECT FROM pg_proc p WHERE p.pronamespace = n.oid))
    )
    SELECT format('%s may not enter the schema %s', login, schema)
    FROM serves
    WHERE NOT coalesce(has_schema_privilege(role, namespace, 'USAGE'), false)
    UNION ALL
    SELECT format('%s may not read %s.%s', login, schema, c.relname)
    FROM serves
    JOIN pg_class c ON c.relnamespace = namespace
    WHERE schema IN ('clinical', 'party', 'audit', 'clinical_door')
      AND c.relkind IN ('r', 'p', 'v', 'm')
      AND c.relname <> '_sqlx_migrations'
      AND NOT coalesce(has_table_privilege(role, c.oid, 'SELECT'), false)
    UNION ALL
    -- The migrations let a login write every table of its own domain but the two
    -- of the access fence, and add to the audit trail.
    SELECT format('%s may not write %s.%s', login, schema, c.relname)
    FROM serves
    JOIN pg_class c ON c.relnamespace = namespace
    WHERE c.relkind IN ('r', 'p')
      AND CASE
              WHEN schema IN ('clinical', 'party')
                  THEN c.relname NOT IN ('_sqlx_migrations', 'access_fence_mode', 'access_fence_key')
                       AND NOT coalesce(has_table_privilege(role, c.oid, 'INSERT')
                                        AND has_table_privilege(role, c.oid, 'UPDATE')
                                        AND has_table_privilege(role, c.oid, 'DELETE'), false)
              WHEN schema = 'audit'
                  THEN c.relname IN ('audit_event', 'audit_event_seal', 'access_log_entry', 'access_log_seal')
                       AND NOT coalesce(has_table_privilege(role, c.oid, 'INSERT'), false)
              ELSE false
          END
    UNION ALL
    SELECT format('%s may not call %s.%s', login, schema, p.proname)
    FROM serves
    JOIN pg_proc p ON p.pronamespace = namespace
    WHERE schema IN ('ext', 'clinical_door', 'party_door')
      AND p.prorettype <> 'trigger'::regtype
      AND NOT coalesce(has_function_privilege(role, p.oid, 'EXECUTE'), false)
    UNION ALL
    SELECT format('%s has no right to the tables a later release adds to %s', login, schema)
    FROM serves
    WHERE schema IN ('clinical', 'party', 'audit')
      AND NOT EXISTS (
          SELECT FROM pg_default_acl d
          CROSS JOIN LATERAL aclexplode(d.defaclacl) a
          WHERE d.defaclnamespace = namespace
            AND d.defaclobjtype = 'r'
            AND a.grantee = role
            AND (d.defaclrole = owner OR pg_get_userbyid(d.defaclrole) = 'ferroehr_migrator'))
$$;

DO $$
DECLARE
    book constant text := 'https://ferroehr.eu/docs/latest/database-operations.html';
    schemas constant name[] := ARRAY['ext', 'clinical', 'party', 'audit', 'clinical_door', 'party_door'];
    group_role text;
    previous   record;
    granted    record;
    said       text;
BEGIN
    -- Who runs this.
    IF NOT (SELECT rolsuper FROM pg_roles WHERE rolname = current_user) THEN
        IF EXISTS (SELECT FROM pg_namespace
                   WHERE nspname = ANY (schemas) AND pg_get_userbyid(nspowner) <> 'ferroehr_migrator') THEN
            RAISE EXCEPTION 'nothing is changed: % is no superuser, and only a superuser can hand over what another login owns', current_user
                USING HINT = 'Without a superuser, move the store through a dump: ' || book || '#without-a-superuser';
        END IF;
        IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = current_user AND rolcreaterole)
           OR NOT EXISTS (SELECT FROM pg_database
                          WHERE datname = current_database() AND pg_get_userbyid(datdba) = current_user) THEN
            RAISE EXCEPTION 'nothing is changed: % can make no logins here', current_user
                USING HINT = 'Run this as a superuser, or as the owner of this database with the attribute CREATEROLE: '
                             || book || '#without-a-superuser';
        END IF;
    END IF;

    -- Whose schemas they are.
    FOR previous IN
        SELECT r.oid, r.rolname
        FROM pg_roles r
        WHERE r.rolname <> 'ferroehr_migrator'
          AND EXISTS (SELECT FROM pg_namespace WHERE nspname = ANY (schemas) AND nspowner = r.oid)
    LOOP
        IF previous.oid = 10 THEN
            -- NOTE: PostgreSQL 19, REASSIGN OWNED: what the bootstrap superuser owns belongs to the
            -- database system, and is never reassigned.
            RAISE EXCEPTION 'nothing is changed: the schemas belong to %, the first superuser of this server, who cannot hand them over', previous.rolname
                USING HINT = 'A dump restored without --role ends like this. Restore it again as the book shows: ' || book || '#restoring';
        END IF;
        IF previous.rolname IN ('ferroehr_clinical', 'ferroehr_party',
            'ferroehr_clinical_reader', 'ferroehr_party_reader', 'ferroehr_verifier') THEN
            RAISE EXCEPTION 'nothing is changed: % owns the schemas, and that name is for a login that owns nothing', previous.rolname
                USING HINT = 'Rename the old login and give the new one its rights: ' || book || '#a-store-made-without-the-roles';
        END IF;
        SELECT string_agg(d.datname, ', ' ORDER BY d.datname) INTO said
        FROM pg_database d
        WHERE d.datname <> current_database()
          AND (d.datdba = previous.oid
               OR EXISTS (SELECT FROM pg_shdepend s
                          WHERE s.dbid = d.oid AND s.refclassid = 'pg_authid'::regclass AND s.refobjid = previous.oid));
        IF said IS NOT NULL THEN
            RAISE EXCEPTION 'nothing is changed: % is in use in another database too: %', previous.rolname, said
                USING HINT = 'Give what it owns there to another role first (REASSIGN OWNED, DROP OWNED, ALTER DATABASE ... OWNER TO).';
        END IF;
    END LOOP;

    -- What the migrator would not get.
    SELECT string_agg(DISTINCT format('%s owns %s.%s', pg_get_userbyid(o.owner), n.nspname, o.name), '; ') INTO said
    FROM pg_namespace n
    JOIN (SELECT relnamespace AS namespace, relowner AS owner, relname AS name, oid, 'pg_class'::regclass AS class
          FROM pg_class WHERE relkind IN ('r', 'p', 'v', 'm', 'S')
          UNION ALL
          SELECT pronamespace, proowner, proname, oid, 'pg_proc'::regclass FROM pg_proc) o ON o.namespace = n.oid
    WHERE n.nspname = ANY (schemas)
      AND pg_get_userbyid(o.owner) <> 'ferroehr_migrator'
      AND NOT EXISTS (SELECT FROM pg_namespace WHERE nspname = ANY (schemas) AND nspowner = o.owner)
      AND NOT EXISTS (SELECT FROM pg_depend e WHERE e.classid = o.class AND e.objid = o.oid AND e.deptype = 'e');
    IF said IS NOT NULL THEN
        RAISE EXCEPTION 'nothing is changed: another role than the owner of the schemas owns a part of the store: %', left(said, 500)
            USING HINT = 'Give each of these to the owner of the schemas (ALTER ... OWNER TO), and run this again.';
    END IF;

    -- What the serving logins may do.
    SELECT string_agg(lacking, '; ') INTO said
    FROM (SELECT lacking FROM pg_temp.logins_lack() AS lacking ORDER BY lacking LIMIT 5) first_five;
    IF said IS NOT NULL THEN
        RAISE EXCEPTION 'nothing is changed: the server could not work on the new logins: %', said
            USING HINT = 'The migrations ran before the roles existed, so the rights were never given. How to give them: '
                         || book || '#a-store-made-without-the-roles';
    END IF;

    FOREACH group_role IN ARRAY ARRAY['ferroehr_migrator', 'ferroehr_clinical', 'ferroehr_party',
        'ferroehr_clinical_reader', 'ferroehr_party_reader', 'ferroehr_verifier']
    LOOP
        IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = group_role) THEN
            EXECUTE format('CREATE ROLE %I NOLOGIN NOINHERIT', group_role);
        END IF;
    END LOOP;

    FOR previous IN
        SELECT r.oid, r.rolname, r.rolsuper
        FROM pg_roles r
        WHERE r.rolname <> 'ferroehr_migrator'
          AND EXISTS (SELECT FROM pg_namespace WHERE nspname = ANY (schemas) AND nspowner = r.oid)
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
            WHERE d.defaclrole = previous.oid
              AND g.oid <> previous.oid
        LOOP
            EXECUTE format('ALTER DEFAULT PRIVILEGES FOR ROLE ferroehr_migrator IN SCHEMA %I GRANT %s ON %s TO %I',
                granted.nspname, granted.privilege_type, granted.objects, granted.rolname);
        END LOOP;
        EXECUTE format('REASSIGN OWNED BY %I TO ferroehr_migrator', previous.rolname);
        IF NOT previous.rolsuper THEN
            EXECUTE format('DROP OWNED BY %I', previous.rolname);
            EXECUTE format('DROP ROLE %I', previous.rolname);
        END IF;
    END LOOP;

    EXECUTE format('ALTER DATABASE %I OWNER TO %I', current_database(), session_user);
    EXECUTE format('GRANT CREATE ON DATABASE %I TO ferroehr_migrator', current_database());

    SELECT string_agg(lacking, '; ') INTO said
    FROM (SELECT lacking FROM pg_temp.logins_lack() AS lacking ORDER BY lacking LIMIT 5) first_five;
    IF said IS NOT NULL THEN
        RAISE EXCEPTION 'nothing is changed: the move would leave the server without its rights: %', said;
    END IF;
END $$;

ALTER ROLE ferroehr_migrator LOGIN;
ALTER ROLE ferroehr_clinical LOGIN;
ALTER ROLE ferroehr_party LOGIN;
ALTER ROLE ferroehr_verifier LOGIN;

COMMIT;
