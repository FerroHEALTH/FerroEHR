-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- ext: the role that reads which migrations ran (#8391).
--
-- A server on migrations = "verify" reads the _sqlx_migrations table of every
-- schema and changes nothing, so a login of this role is enough for it. The
-- server grants the reads after each preparation (crate::db::verifier), once
-- the tables exist.
--
-- As in 0001, a migrator without CREATEROLE skips the role with a NOTICE, and
-- making it becomes a deployment step.
--
-- No openEHR spec governs database roles: our own design.
--
-- Runs with search_path = ext.

DO $$
BEGIN
    IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_verifier') THEN
        CREATE ROLE ferroehr_verifier NOLOGIN NOINHERIT;
    END IF;
EXCEPTION WHEN insufficient_privilege THEN
    RAISE NOTICE 'skipping role creation (no CREATEROLE privilege): create ferroehr_verifier at deployment';
END $$;
