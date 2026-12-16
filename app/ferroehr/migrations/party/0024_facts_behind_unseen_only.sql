-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the caller facts check reads only the stamps a snapshot can miss
-- (#7704).
--
-- A transaction id the snapshot held did not see is one at or above its
-- xmax or one in its in-progress list; every other id from xmin up is one
-- it saw (PostgreSQL 19, "Transaction ID and Snapshot Information
-- Functions", pg_snapshot components). The check scanned from the newest
-- stamp down to xmin and removed every stamp in [xmin, xmax) the snapshot
-- saw, so one transaction holding an xid while stamps were written made
-- every later call walk all of them. It still reads the newest stamps from
-- xmin up, now at most 32: when fewer are there, they are every stamp the
-- snapshot could miss; when 32 are there and it saw all of them, every
-- stamp lies below xmax, and it missed one only when a stamp's transaction
-- is in its in-progress list, one index search. The answer is the same for
-- every snapshot.
--
-- No openEHR spec governs the copies or their stamps: our own design.
--
-- Runs with search_path = party, ext, public.

-- Whether a stamp's transaction is in the snapshot's in-progress list. It
-- is STRICT around a body that is not, so PostgreSQL keeps it a call
-- (PostgreSQL wiki, "Inlining of SQL functions"): it is planned only when
-- the check needs it, and the check's statement names the stamp table once.
CREATE FUNCTION facts_in_progress(held pg_snapshot) RETURNS boolean
    LANGUAGE sql STABLE STRICT PARALLEL SAFE
BEGIN ATOMIC
    SELECT EXISTS (SELECT FROM binding_caller_fact_party p
                    WHERE p.stamped_xid = ANY (ARRAY(SELECT pg_snapshot_xip(held))));
END;
COMMENT ON FUNCTION facts_in_progress(pg_snapshot) IS 'Whether binding_caller_fact_party holds a stamp of a transaction in the in-progress list of the snapshot held. Our own design (#7704).';

CREATE OR REPLACE FUNCTION facts_behind(held pg_snapshot) RETURNS boolean
    LANGUAGE sql STABLE PARALLEL SAFE
BEGIN ATOMIC
    SELECT held IS NULL OR coalesce(
        (SELECT CASE WHEN bool_or(NOT pg_visible_in_snapshot(n.stamped_xid, held)) THEN true
                     WHEN count(*) < 32 THEN false END
           FROM (SELECT p.stamped_xid FROM binding_caller_fact_party p
                  WHERE p.stamped_xid >= pg_snapshot_xmin(held)
                  ORDER BY p.stamped_xid DESC
                  LIMIT 32) n),
        facts_in_progress(held));
END;
COMMENT ON FUNCTION facts_behind(pg_snapshot) IS 'Whether binding_caller_fact_party holds a stamp the snapshot held did not see (at or above its xmax, or in its in-progress list), so a copy read under it is behind; true for no snapshot. Our own design (#6074, #7704).';

REVOKE ALL ON FUNCTION facts_in_progress(held pg_snapshot) FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT EXECUTE ON FUNCTION facts_in_progress(held pg_snapshot)
            TO ferroehr_party, ferroehr_party_reader;
    END IF;
END
$$;
