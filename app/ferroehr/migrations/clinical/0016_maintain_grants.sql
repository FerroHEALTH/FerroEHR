-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the writer role may analyze every table of the schema (#7488).
--
-- The serving process analyzes a table a bulk write left behind its
-- statistics, before autovacuum's next visit (`db::parent_statistics`), so
-- the writer role holds MAINTAIN on every table here and on every table a
-- later file creates, beside the partitioned parents 0010 grants it on.
-- MAINTAIN allows VACUUM, ANALYZE, CLUSTER, REFRESH MATERIALIZED VIEW,
-- REINDEX and LOCK TABLE, and no change to a row (PostgreSQL 18,
-- "Privileges"). The migration bookkeeping stays read-only.
--
-- The grants run only when the runtime role exists; without it the block is
-- skipped. No openEHR spec governs database roles: our own design.

DO $$
DECLARE
    tables text;
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        SELECT string_agg(format('%I.%I', schemaname, tablename), ', ' ORDER BY tablename)
          INTO tables
          FROM pg_tables
         WHERE schemaname = 'clinical' AND tablename <> '_sqlx_migrations';
        IF tables IS NOT NULL THEN
            EXECUTE format('GRANT MAINTAIN ON TABLE %s TO ferroehr_clinical', tables);
        END IF;
        ALTER DEFAULT PRIVILEGES IN SCHEMA clinical GRANT MAINTAIN ON TABLES TO ferroehr_clinical;
    END IF;
END $$;
