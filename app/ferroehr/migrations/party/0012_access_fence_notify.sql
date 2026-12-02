-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a raised access fence notifies every replica's copier (#6983).
--
-- Where the party domain has its own database, the service copies the
-- fences the clinical database has not seen. A change that raised fences
-- copies its own before it answers; this notification only wakes the copier
-- of every replica for what another replica's change or a crash left, in
-- place of reading the store once a second. PostgreSQL delivers a NOTIFY
-- only when the notifying transaction commits, so a rolled-back raise wakes
-- no one, and folds identical notifications of one transaction into one
-- (PostgreSQL 19, NOTIFY). The payload is empty: no party, digest or
-- revision leaves the party database. Where the party domain shares the
-- clinical database (access_fence_mode.door) the commit raises the fence in
-- the clinical database itself, and nothing is sent.
--
-- No openEHR spec governs the copies or their fences: our own design.
--
-- Runs with search_path = party, ext, public.

-- It runs as its owner, so a raise reads the mode whichever role wrote the
-- fence row.
CREATE FUNCTION access_fence_notify() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, party
    AS $$
BEGIN
    IF NOT (SELECT m.door FROM party.access_fence_mode m) THEN
        PERFORM pg_notify('ferroehr_access_fence', '');
    END IF;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION access_fence_notify() IS 'Notifies ferroehr_access_fence, with an empty payload, when a fence is raised and the service copies the fences (access_fence_mode.door off); delivered only if the raising transaction commits (#6983).';

CREATE TRIGGER access_fence_party_notified AFTER INSERT OR UPDATE OF revision ON access_fence_party
    FOR EACH ROW EXECUTE FUNCTION access_fence_notify();

REVOKE ALL ON FUNCTION access_fence_notify() FROM PUBLIC;
