-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: what was withdrawn, for the journal outside this database (#8361).
--
-- A restore brings back what was withdrawn after its backup. GDPR Art. 5(2),
-- 17, 18 and 21 and Regulation (EU) 2025/327 Art. 8 and 10 do not end with a
-- restore, and Art. 32(1)(c) asks that access to the data comes back whole.
-- Each such act notes its party in its own transaction, and the server copies what
-- the party gives access to by then to the journal ([recovery] journal_dir). An
-- act on a party is never refused: an access that is ended has to end at once, also
-- while the journal cannot be written.
--
-- No openEHR spec governs a restore: our own design.
--
-- Runs with search_path = party, ext, public.

-- What waits to be taken up in withdrawal: the object of each act, written by the
-- statement that does it. The server that copies empties it within a second, so it
-- needs no key and no index.
CREATE TABLE withdrawal_note (
    object_id uuid NOT NULL
);
COMMENT ON TABLE withdrawal_note IS 'The parties that were erased or changed since the server last took such acts up in withdrawal, by id alone. Our own design (#8361).';

CREATE TABLE withdrawal (
    -- The party or the relationship; the highest id is the empty lines.
    object_id uuid NOT NULL,
    -- What names the newest act on it, here and in the journal.
    id        uuid NOT NULL DEFAULT gen_random_uuid(),
    -- The newest line of the journal about it, which the next one replaces.
    number    bigint,
    -- Whether an act on it has no line yet.
    waits     boolean NOT NULL DEFAULT true,
    -- After a restore: what its line says is not in force yet.
    owed      boolean NOT NULL DEFAULT false,
    CONSTRAINT pk_withdrawal PRIMARY KEY (object_id),
    CONSTRAINT ck_withdrawal_line CHECK (number IS NOT NULL OR (waits AND NOT owed))
);
CREATE INDEX ix_withdrawal_waiting ON withdrawal (object_id) WHERE waits;
CREATE INDEX ix_withdrawal_owed ON withdrawal (object_id) WHERE owed;
COMMENT ON TABLE withdrawal IS 'The objects something was withdrawn on, by id alone and once each, until no backup is older than it: what the journal outside the database is written from and what a restored store still owes. Our own design (#8361).';

-- Where this store stands in its journal.
CREATE TABLE withdrawal_head (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    -- The newest line and the digest of its file; 0 before the first.
    number    bigint NOT NULL DEFAULT 0,
    digest    text NOT NULL DEFAULT '',
    -- The journal cannot be written, as the server that copies found it.
    refusing  boolean NOT NULL DEFAULT false,
    -- Whether a journal is kept, which only a person ends: a server without
    -- [recovery] does not serve a store that keeps one. While none is, an act
    -- leaves no note, so none stays for ever (GDPR Art. 5(1)(e)).
    kept      boolean NOT NULL DEFAULT false
);
INSERT INTO withdrawal_head (singleton) VALUES (true);
COMMENT ON TABLE withdrawal_head IS 'The newest line of the journal this store knows, whose row lock keeps the lines of every server process in one order, whether one is kept, and whether it can be written. Our own design (#8361).';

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
