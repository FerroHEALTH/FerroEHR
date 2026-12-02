-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: per-party grant stamps in place of the grant revision singleton
-- (#6973).
--
-- A transaction that changes a grant row (binding_client, binding_capability,
-- binding_provider) moved binding_grant_revision.revision and notified
-- ferroehr_policy_grants, so grant commits about different parties queued on
-- that row's lock to the commit, and on the notification: PostgreSQL delivers
-- the notifications of different transactions in the order the transactions
-- committed (PostgreSQL 19, NOTIFY). It now stamps each party whose grant
-- rows it changed with its transaction id, one row per party, the nil UUID
-- for a refill, and notifies nothing. A replica's grants copy holds the
-- snapshot it was loaded or confirmed at; the newest stamp below that
-- snapshot's xmin proves the copy current, since a stamp a snapshot did not
-- see has an xid at or above its xmin (PostgreSQL 19, "Transaction ID and
-- Snapshot Information Functions"); otherwise one exact read says whether a
-- stamp is unseen: stamped_xid >= pg_snapshot_xmin(held) AND NOT
-- pg_visible_in_snapshot(stamped_xid, held). A stamp is overwritten only by a
-- transaction that waited for the row lock of the one before it, so a stamp
-- a snapshot did not see is never hidden by a later one it did see.
--
-- No openEHR spec governs the copies or their stamps: our own design.
--
-- Runs with search_path = party, ext, public.

-- ── binding_grant_stamp ─────────────────────────────────────────────────────
CREATE TABLE binding_grant_stamp (
    -- A party whose grant rows a transaction changed; the nil UUID for a
    -- change of every party (a refill).
    party_id    uuid PRIMARY KEY,
    stamped_xid xid8 NOT NULL
);
CREATE INDEX ix_binding_grant_stamp_stamped ON binding_grant_stamp (stamped_xid);
COMMENT ON TABLE binding_grant_stamp IS 'The transaction that last changed the grant rows (binding_client, binding_capability, binding_provider) of each party; the nil UUID for a refill. Our own design (#6973).';
COMMENT ON COLUMN binding_grant_stamp.stamped_xid IS 'pg_current_xact_id() of the transaction that last stamped the party.';

-- The transaction of the newest grant stamp, 0 before the first; below the
-- xmin of the snapshot a grants copy holds, it proves the copy saw every
-- stamp. A backward scan of ix_binding_grant_stamp_stamped.
CREATE FUNCTION binding_grant_newest() RETURNS bigint
    LANGUAGE sql STABLE PARALLEL SAFE
BEGIN ATOMIC
    SELECT coalesce((SELECT s.stamped_xid::text::bigint FROM binding_grant_stamp s
                      ORDER BY s.stamped_xid DESC LIMIT 1), 0);
END;
COMMENT ON FUNCTION binding_grant_newest() IS 'pg_current_xact_id() of the transaction that wrote the newest grant stamp, 0 before the first; below the xmin of a snapshot, it proves the snapshot saw every stamp. Our own design (#6973).';

-- Whether a grant stamp exists that the snapshot held did not see; true for
-- a copy never loaded (NULL). The xmin bound keeps it a range scan of
-- ix_binding_grant_stamp_stamped.
CREATE FUNCTION binding_grants_unseen(held pg_snapshot) RETURNS boolean
    LANGUAGE sql STABLE PARALLEL SAFE
BEGIN ATOMIC
    SELECT held IS NULL OR EXISTS (
        SELECT FROM binding_grant_stamp s
         WHERE s.stamped_xid >= pg_snapshot_xmin(held)
           AND NOT pg_visible_in_snapshot(s.stamped_xid, held));
END;
COMMENT ON FUNCTION binding_grants_unseen(pg_snapshot) IS 'Whether binding_grant_stamp holds a stamp the snapshot held did not see; true for no snapshot. Our own design (#6973).';

-- The door returns the newest grant stamp's transaction where it returned
-- the grant revision, a number that carries no personal data, so a ride
-- judges its grants copy against the xmin of the snapshot the copy holds
-- (#6320, #6973). Its signature and its result's shape are unchanged.
CREATE OR REPLACE FUNCTION party_door.party_revisions(held pg_snapshot)
RETURNS TABLE (grants bigint, facts_behind boolean, bindings bigint)
LANGUAGE sql STABLE SECURITY DEFINER
SET search_path = party, pg_catalog
AS $$
    SELECT party.binding_grant_newest(), party.facts_behind(held), party.binding_newest()
$$;
COMMENT ON FUNCTION party_door.party_revisions(pg_snapshot) IS 'The transaction of the newest grant stamp, whether a caller facts stamp exists that the snapshot held did not see, and the transaction of the newest binding stamp, the only party facts a clinical statement reads. Our own design (#6320, #6074, #6875, #6973).';

DROP TABLE binding_grant_revision;

REVOKE ALL ON FUNCTION
    binding_grant_newest(),
    binding_grants_unseen(held pg_snapshot)
    FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION
            binding_grant_newest(),
            binding_grants_unseen(held pg_snapshot)
            TO ferroehr_party, ferroehr_party_reader;
    ELSE
        RAISE NOTICE 'skipping the grant stamp grants (roles absent: see the role block NOTICE of ext)';
    END IF;
END $$;
