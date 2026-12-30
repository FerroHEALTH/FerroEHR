-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the events of the CONTRIBUTIONs an erasure deletes go in one reading of the
-- outbox (#8785).
--
-- fk_event_outbox_contribution read the outbox whole for each CONTRIBUTION that went,
-- since no index has its column. An index would cost each commit that writes an event
-- one entry more, for a question only an erasure asks (GDPR Art. 17). So the key goes
-- and a trigger does what it did: it runs once for each statement that deletes
-- CONTRIBUTIONs, whichever server sends it. A commit then looks for no CONTRIBUTION
-- it has just written.
--
-- The key also refused an event of a CONTRIBUTION that is gone. A commit writes both
-- in one transaction; crate::extensions::outbox::lifted, which writes events of
-- earlier commits, holds the CONTRIBUTIONs itself.
--
-- The IS TRUE keeps the subquery a filter of one scan of the outbox: a bare IN may become
-- a join that reads the outbox once for each CONTRIBUTION. The statement has no parameter,
-- so a session plans it once.
--
-- Both tables are locked in the order a commit writes them, for a change of the
-- catalog alone.
--
-- No openEHR spec governs eventing: our own design.
--
-- Runs with search_path = clinical, ext, public.

LOCK TABLE contribution, event_outbox IN ACCESS EXCLUSIVE MODE;

ALTER TABLE event_outbox DROP CONSTRAINT fk_event_outbox_contribution;

COMMENT ON COLUMN event_outbox.contribution_id IS 'The announced commit; NULL on an erasure tombstone, whose EHR has no contribution left. No foreign key: a statement that writes an event writes its CONTRIBUTION in the same transaction or holds it (FOR KEY SHARE), so that an erasure leaves no event behind (#8785).';

CREATE FUNCTION contribution_events_deleted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    IF EXISTS (SELECT FROM gone) THEN
        DELETE FROM event_outbox o
         WHERE (o.contribution_id IN (SELECT g.id FROM gone g)) IS TRUE;
    END IF;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION contribution_events_deleted() FROM PUBLIC;
COMMENT ON FUNCTION contribution_events_deleted() IS 'Deletes the outbox events of the CONTRIBUTIONs a statement deleted, in one reading of the outbox. Our own design (#8785).';

CREATE TRIGGER contribution_events_deleted AFTER DELETE ON contribution
    REFERENCING OLD TABLE AS gone
    FOR EACH STATEMENT EXECUTE FUNCTION contribution_events_deleted();
