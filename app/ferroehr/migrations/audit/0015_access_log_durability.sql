-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: what a server crash may have taken from the access log (#7674).
--
-- Under [audit.store] read_durability = "wal_writer" a read's entry answers
-- once committed, and PostgreSQL flushes it within three times
-- wal_writer_delay; a crash in that window loses the commit (PostgreSQL 19
-- docs, "Asynchronous Commit"). Each running writer keeps the entries it
-- answered until it sees them flushed, and records here how far its answers
-- are durable, so a crash that took the writer down too is written into the
-- log as a gap, never lost silently.
--
-- access_log_boot is UNLOGGED on purpose: PostgreSQL empties an unlogged
-- table in crash recovery and keeps it across a clean shutdown (docs,
-- "CREATE TABLE", UNLOGGED), and a standby holds none of it, so a token that
-- changed says a crash or a failover happened in between, and only then.
--
-- No openEHR spec governs audit storage: our own design.

CREATE UNLOGGED TABLE audit.access_log_boot (
    singleton boolean     PRIMARY KEY DEFAULT true,
    token     uuid        NOT NULL,
    created   timestamptz NOT NULL DEFAULT pg_catalog.now(),
    CONSTRAINT ck_access_log_boot_singleton CHECK (singleton)
);

-- One row per running writer that answers before the flush: every entry it
-- answered before durable_through is durable, under the server boot token
-- it last saw; last_seen moves at least every 30 s while it runs, and a
-- writer that stops cleanly removes its row.
CREATE TABLE audit.access_log_durability (
    run_id          uuid        PRIMARY KEY,
    boot_token      uuid        NOT NULL,
    durable_through timestamptz NOT NULL,
    last_seen       timestamptz NOT NULL
);

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT SELECT, INSERT ON TABLE audit.access_log_boot TO ferroehr_clinical;
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE audit.access_log_durability
            TO ferroehr_clinical;
    ELSE
        RAISE NOTICE 'the runtime roles do not exist: the grants of the access log''s durability are skipped';
    END IF;
END;
$$;
