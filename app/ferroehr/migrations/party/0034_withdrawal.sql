-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: what was withdrawn, for the journal outside this database (#8361).
--
-- A restore brings back what was withdrawn after its backup. GDPR Art. 5(2),
-- 17, 18 and 21 and Regulation (EU) 2025/327 Art. 8 and 10 do not end with a
-- restore, and Art. 32(1)(c) asks that access to the data comes back whole.
-- Each such act is noted in its own transaction, and the server copies the notes
-- to the journal ([recovery] journal_dir). A note holds ids alone.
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
    refusing  boolean NOT NULL DEFAULT false,
    -- Whether a journal is kept. While none is, an act leaves no note, so none
    -- stays for ever (GDPR Art. 5(1)(e)).
    kept      boolean NOT NULL DEFAULT false,
    -- When a journal that was kept no longer was; nobody can say what was
    -- withdrawn from then on.
    stopped_at timestamptz,
    CONSTRAINT ck_withdrawal_head_stopped CHECK (stopped_at IS NULL OR NOT kept)
);
INSERT INTO withdrawal_head (singleton) VALUES (true);
COMMENT ON TABLE withdrawal_head IS 'The newest line of the journal this store knows, whose row lock keeps the lines of every server process in one order, whether one is kept, and whether it can be written. Our own design (#8361).';

-- What waits to be taken up in withdrawal: a row for each act, written by the
-- statement that does it, so an act runs no statement more. The server that
-- copies empties it within a second, so it needs no key and no index. It never
-- refuses an act: an access that is ended has to end at once, also while the
-- journal cannot be written.
CREATE TABLE withdrawal_note (
    made_at   timestamptz NOT NULL DEFAULT clock_timestamp(),
    -- What will name the act in withdrawal and in the journal.
    id        uuid NOT NULL DEFAULT gen_random_uuid(),
    object_id uuid NOT NULL,
    -- The state of the version that was written (RM common master06 §Version
    -- Lifecycle); NULL where the party was erased.
    lifecycle_state text
);
COMMENT ON TABLE withdrawal_note IS 'The parties that were erased, deleted, set inactive or changed since the server last took such acts up in withdrawal, by ids alone. Our own design (#8361).';

-- The commit of a version that may end an access writes its note itself. A party
-- that is erased leaves no version, so its head notes it, once for a statement.
CREATE FUNCTION withdrawal_noted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    INSERT INTO withdrawal_note (object_id) SELECT vo_id FROM gone
     WHERE (SELECT h.kept FROM withdrawal_head h);
    RETURN NULL;
END;
$$;
-- PUBLIC holds EXECUTE by default, which would reach across the domains.
REVOKE ALL ON FUNCTION withdrawal_noted() FROM PUBLIC;
COMMENT ON FUNCTION withdrawal_noted() IS 'Notes in withdrawal_note the parties a statement erased. Our own design (#8361).';
CREATE TRIGGER vo_head_withdrawn AFTER DELETE ON vo_head
    REFERENCING OLD TABLE AS gone
    FOR EACH STATEMENT EXECUTE FUNCTION withdrawal_noted();

-- The party domain holds no EHR, so every entry of this index had the one key
-- NULL, and nothing reads a party contribution by it. A commit writes one index
-- entry fewer. Dropping it locks the table until the file ends.
DROP INDEX idx_contribution_ehr_id;
