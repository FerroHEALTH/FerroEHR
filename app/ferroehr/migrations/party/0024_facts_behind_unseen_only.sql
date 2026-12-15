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
-- every later call walk all of them. It now reads the newest stamp at or
-- above xmin once: none, and the snapshot saw every stamp; at or above
-- xmax, and it missed that one; otherwise every stamp lies below xmax and
-- it missed one only when a stamp's transaction is in its in-progress list,
-- one more index search. The answer is the same for every snapshot.
--
-- No openEHR spec governs the copies or their stamps: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE OR REPLACE FUNCTION facts_behind(held pg_snapshot) RETURNS boolean
    LANGUAGE sql STABLE PARALLEL SAFE
BEGIN ATOMIC
    WITH n AS MATERIALIZED (
        SELECT (SELECT p.stamped_xid FROM binding_caller_fact_party p
                 WHERE p.stamped_xid >= pg_snapshot_xmin(held)
                 ORDER BY p.stamped_xid DESC
                 LIMIT 1) AS newest)
    SELECT held IS NULL OR CASE
        WHEN n.newest IS NULL THEN false
        WHEN n.newest >= pg_snapshot_xmax(held) THEN true
        ELSE EXISTS (SELECT FROM binding_caller_fact_party p
                      WHERE p.stamped_xid = ANY (ARRAY(SELECT pg_snapshot_xip(held))))
    END
      FROM n;
END;
COMMENT ON FUNCTION facts_behind(pg_snapshot) IS 'Whether binding_caller_fact_party holds a stamp the snapshot held did not see (at or above its xmax, or in its in-progress list), so a copy read under it is behind; true for no snapshot. Our own design (#6074, #7704).';
