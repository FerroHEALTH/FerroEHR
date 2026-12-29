-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: what was withdrawn, for the journal outside this database (#8361).
--
-- A restore brings back what was withdrawn after its backup. GDPR Art. 5(2),
-- 17, 18 and 21 and Regulation (EU) 2025/327 Art. 8 and 10 do not end with a
-- restore, and Art. 32(1)(c) asks that access to the data comes back whole.
-- Each such act notes its EHR in its own transaction, whatever route it came by.
-- The server copies what the EHR gives access to by then to the journal
-- ([recovery] journal_dir). An erased EHR is noted by its row in ehr_deletion,
-- changed access settings by the trigger that announces them, so neither runs a
-- statement more; a trigger of its own notes each other act.
--
-- No openEHR spec governs a restore: our own design.
--
-- Runs with search_path = clinical, ext, public.

-- What waits to be taken up in withdrawal: the object of each act, written by the
-- statement that does it. The server that copies empties it within a second, so it
-- needs no key and no index.
CREATE TABLE withdrawal_note (
    object_id uuid NOT NULL
);
COMMENT ON TABLE withdrawal_note IS 'The EHRs something was withdrawn on since the server last took such acts up in withdrawal, by id alone; the nil id stands for the access policy. Our own design (#8361).';

CREATE TABLE withdrawal (
    -- The EHR; the nil id is the access policy, the highest one the empty lines.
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

-- Notes the EHR the column TG_ARGV[0] names, or the access policy. While the
-- journal cannot be written it refuses the act, before anything of it is
-- committed, so nobody is told it was done.
CREATE FUNCTION withdrawal_noted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    INSERT INTO withdrawal_note (object_id)
    SELECT COALESCE((to_jsonb(NEW) ->> TG_ARGV[0])::uuid,
                    '00000000-0000-0000-0000-000000000000')
      FROM withdrawal_head h WHERE h.kept AND NOT h.refusing;
    IF NOT FOUND AND (SELECT h.kept FROM withdrawal_head h) THEN
        RAISE EXCEPTION 'the journal of withdrawals cannot be written, so nothing was changed'
            USING ERRCODE = 'FE361';
    END IF;
    RETURN NULL;
END;
$$;
-- PUBLIC holds EXECUTE by default, which would reach across the domains.
REVOKE ALL ON FUNCTION withdrawal_noted() FROM PUBLIC;
COMMENT ON FUNCTION withdrawal_noted() IS 'Notes in withdrawal_note the EHR an act was about; refuses it while the journal cannot be written. Our own design (#8361).';

CREATE TRIGGER restriction_withdrawn AFTER INSERT OR UPDATE ON restriction
    FOR EACH ROW EXECUTE FUNCTION withdrawal_noted('ehr_id');
-- Regulation (EU) 2025/327 Art. 3(3): a hold a professional placed keeps a result from
-- the person until it is explained to them, so a restore that loses it shows the result
-- first. One placed by category comes with its document, which a backup has or lacks as
-- a whole, and is noted when it is released.
CREATE TRIGGER access_delay_placed AFTER INSERT ON access_delay
    FOR EACH ROW WHEN (NEW.basis = 'professional')
    EXECUTE FUNCTION withdrawal_noted('ehr_id');
CREATE TRIGGER access_delay_released AFTER UPDATE OF released_at ON access_delay
    FOR EACH ROW WHEN (OLD.released_at IS DISTINCT FROM NEW.released_at)
    EXECUTE FUNCTION withdrawal_noted('ehr_id');
CREATE TRIGGER ehr_objection_withdrawn
    AFTER UPDATE OF research_objected_at, research_objection_ground ON ehr
    FOR EACH ROW WHEN (OLD.research_objected_at IS DISTINCT FROM NEW.research_objected_at
        OR OLD.research_objection_ground IS DISTINCT FROM NEW.research_objection_ground)
    EXECUTE FUNCTION withdrawal_noted('id');
-- RM ehr master04 §EHR Status: is_queryable takes an EHR out of population
-- queries, is_modifiable closes its contents, and the subject says whose record
-- it is, so a corrected one ends the access of who it named before.
CREATE TRIGGER ehr_status_withdrawn
    AFTER UPDATE OF is_queryable, is_modifiable, subject_id, subject_namespace ON ehr
    FOR EACH ROW WHEN (OLD.is_queryable <> NEW.is_queryable
        OR OLD.is_modifiable <> NEW.is_modifiable
        OR (OLD.subject_id, OLD.subject_namespace)
           IS DISTINCT FROM (NEW.subject_id, NEW.subject_namespace))
    EXECUTE FUNCTION withdrawal_noted('id');
CREATE TRIGGER policy_register_withdrawn AFTER INSERT OR UPDATE ON policy_register
    FOR EACH ROW EXECUTE FUNCTION withdrawal_noted('');
CREATE TRIGGER access_policy_version_withdrawn AFTER INSERT ON access_policy_version
    FOR EACH ROW EXECUTE FUNCTION withdrawal_noted('');

-- The register of deleted EHRs is the note of an erasure: the statement that
-- deletes an EHR writes its row, and the server that copies takes the row up in
-- withdrawal. A deletion of before this migration is no act to copy, and the
-- constant default rewrites no row (PostgreSQL ALTER TABLE, ADD COLUMN).
ALTER TABLE ehr_deletion ADD COLUMN journaled boolean NOT NULL DEFAULT true;
ALTER TABLE ehr_deletion ALTER COLUMN journaled SET DEFAULT false;
COMMENT ON COLUMN ehr_deletion.journaled IS 'Whether the erasure is taken up in withdrawal, from which the journal outside the database is written (#8361).';

-- A change to an EHR's settings row notifies every replica at commit, as before,
-- and is noted by the same statement. The first version of an EHR_ACCESS comes
-- with its EHR and withdraws nothing, and a row that goes counts
-- only when a newer version stands: not in a refill, nor with an erased EHR.
CREATE OR REPLACE FUNCTION access_settings_notify() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
DECLARE
    r access_settings;
    changed boolean := true;
    refused boolean;
    told text;
BEGIN
    IF TG_OP = 'DELETE' THEN
        r := OLD;
    ELSE
        r := NEW;
        changed := NEW.sys_version > 1
            AND (OLD.vo_id, OLD.sys_version) IS DISTINCT FROM (NEW.vo_id, NEW.sys_version);
    END IF;
    WITH act AS MATERIALIZED (
        SELECT h.refusing, h.kept AND changed AND (TG_OP <> 'DELETE' OR EXISTS (
                   SELECT FROM vo_head v
                    WHERE v.vo_id = r.vo_id AND v.head_sys_version > r.sys_version)) AS withdraws
          FROM withdrawal_head h),
    noted AS (
        INSERT INTO withdrawal_note (object_id)
        SELECT r.ehr_id FROM act
         WHERE act.withdraws AND NOT act.refusing)
    SELECT act.withdraws AND act.refusing, pg_notify('ferroehr_ehr_access', r.ehr_id::text)::text
      INTO refused, told FROM act;
    IF refused THEN
        RAISE EXCEPTION 'the journal of withdrawals cannot be written, so nothing was changed'
            USING ERRCODE = 'FE361';
    END IF;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION access_settings_notify() IS 'Notifies every replica of a changed settings row and notes its EHR in withdrawal_note; refuses it while the journal cannot be written (#8361).';
