-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: what was withdrawn, for the journal outside this database (#8361).
--
-- A restore brings back what was withdrawn after its backup. GDPR Art. 5(2),
-- 17, 18 and 21 and Regulation (EU) 2025/327 Art. 8 and 10 do not end with a
-- restore, and Art. 32(1)(c) asks that access to the data comes back whole.
-- A trigger notes each such act in its own transaction, whatever route it came
-- by, and the server copies the notes to the journal ([recovery] journal_dir).
-- A note holds ids alone.
--
-- No openEHR spec governs a restore: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE TABLE withdrawal (
    -- The order the acts are copied in.
    seq       bigint GENERATED ALWAYS AS IDENTITY,
    -- What names the act here and in the journal.
    id        uuid NOT NULL DEFAULT gen_random_uuid(),
    made_at   timestamptz NOT NULL DEFAULT clock_timestamp(),
    kind      text NOT NULL,
    ehr_id    uuid,
    object_id uuid,
    -- The line of the journal that holds it; NULL while it waits.
    number    bigint,
    -- After a restore: the act came from the journal and is not in force yet.
    owed      boolean NOT NULL DEFAULT false,
    -- Why a person closed it without doing it again.
    closed    text,
    CONSTRAINT pk_withdrawal PRIMARY KEY (seq),
    CONSTRAINT uq_withdrawal_id UNIQUE (id),
    CONSTRAINT ck_withdrawal_kind CHECK (kind IN ('start', 'party_erased', 'party_deleted', 'party_inactive', 'party_changed')),
    CONSTRAINT ck_withdrawal_owed CHECK (NOT owed OR (number IS NOT NULL AND closed IS NULL))
);
CREATE INDEX ix_withdrawal_waiting ON withdrawal (seq) WHERE number IS NULL;
CREATE INDEX ix_withdrawal_owed ON withdrawal (seq) WHERE owed;
-- The rest are partial, so an act writes no entry for what it does not name.
CREATE UNIQUE INDEX uq_withdrawal_number ON withdrawal (number) WHERE number IS NOT NULL;
CREATE INDEX ix_withdrawal_object ON withdrawal (object_id) WHERE object_id IS NOT NULL;
CREATE INDEX ix_withdrawal_ehr ON withdrawal (ehr_id) WHERE ehr_id IS NOT NULL;
COMMENT ON TABLE withdrawal IS 'Each act that took something away from a use or a user, by ids alone, until no backup is older than it: what the journal outside the database is written from and what a restored store still owes. Our own design (#8361).';

-- Where this store stands in its journal.
CREATE TABLE withdrawal_head (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    -- The newest line and the digest of its file; 0 before the first.
    number    bigint NOT NULL DEFAULT 0,
    digest    text NOT NULL DEFAULT '',
    -- The journal cannot be written, as the server that copies found it.
    refusing  boolean NOT NULL DEFAULT false
);
INSERT INTO withdrawal_head (singleton) VALUES (true);
COMMENT ON TABLE withdrawal_head IS 'The newest line of the journal this store knows, whose row lock keeps the lines of every server process in one order, and whether the journal can be written. Our own design (#8361).';

-- Notes the act. It never refuses one: an access that is ended has to end at
-- once, also while the journal cannot be written.
CREATE FUNCTION withdrawal_noted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
DECLARE
    act text := 'party_erased';
    party uuid;
    woken text;
BEGIN
    IF TG_OP = 'DELETE' THEN
        party := OLD.vo_id;
    ELSE
        party := NEW.vo_id;
        act := CASE NEW.lifecycle_state WHEN '523' THEN 'party_deleted'
                   WHEN '800' THEN 'party_inactive' WHEN '801' THEN 'party_inactive'
                   ELSE 'party_changed' END;
    END IF;
    -- One statement notes it and wakes the server that copies, once this is committed.
    INSERT INTO withdrawal (kind, object_id) VALUES (act, party)
    RETURNING pg_notify('ferroehr_withdrawal', '')::text INTO woken;
    RETURN NULL;
END;
$$;
-- PUBLIC holds EXECUTE by default, which would reach across the domains.
REVOKE ALL ON FUNCTION withdrawal_noted() FROM PUBLIC;
COMMENT ON FUNCTION withdrawal_noted() IS 'Notes in withdrawal that a party was erased, deleted, set inactive or changed. Our own design (#8361).';

CREATE TRIGGER vo_head_withdrawn AFTER DELETE ON vo_head
    FOR EACH ROW EXECUTE FUNCTION withdrawal_noted();
-- A PERSON, an AGENT and an ORGANISATION are noted when they are deleted or set
-- inactive (RM common master06 §Version Lifecycle); a change of a ROLE, a GROUP
-- or a PARTY_RELATIONSHIP may end an access, so each is noted.
CREATE TRIGGER version_withdrawn AFTER INSERT ON version
    FOR EACH ROW WHEN (NEW.sys_version > 1 AND NEW.tier = 'hot'
        AND (NEW.kind IN ('ROLE', 'GROUP', 'PARTY_RELATIONSHIP')
             OR NEW.lifecycle_state IN ('523', '800', '801')))
    EXECUTE FUNCTION withdrawal_noted();
