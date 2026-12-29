-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: what was withdrawn, for the journal outside this database (#8361).
--
-- A restore brings back what was withdrawn after its backup. GDPR Art. 5(2),
-- 17, 18 and 21 and Regulation (EU) 2025/327 Art. 8 and 10 do not end with a
-- restore, and Art. 32(1)(c) asks that access to the data comes back whole.
-- Each such act is noted in its own transaction, whatever route it came by, and
-- the server copies the notes to the journal ([recovery] journal_dir). A note
-- holds ids alone. An erased EHR is noted by its row in ehr_deletion, changed
-- access settings by the trigger that announces them, so neither runs a
-- statement more; a trigger of its own notes each other act.
--
-- No openEHR spec governs a restore: our own design.
--
-- Runs with search_path = clinical, ext, public.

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
    CONSTRAINT ck_withdrawal_kind CHECK (kind IN ('start', 'ehr_erased', 'restriction', 'research_objection', 'ehr_status',
                    'access_settings', 'access_policy')),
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

-- Notes the act. While the journal cannot be written it refuses it, before
-- anything of it is committed, so nobody is told it was done.
CREATE FUNCTION withdrawal_noted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
DECLARE
    r jsonb := to_jsonb(NEW);
BEGIN
    INSERT INTO withdrawal (kind, ehr_id, object_id)
    SELECT TG_ARGV[0],
           CASE WHEN TG_ARGV[1] <> '' THEN (r ->> TG_ARGV[1])::uuid END,
           CASE WHEN TG_ARGV[2] <> '' THEN (r ->> TG_ARGV[2])::uuid END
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
COMMENT ON FUNCTION withdrawal_noted() IS 'Notes an act in withdrawal: its kind and the columns that hold the EHR and the object; refuses it while the journal cannot be written. Our own design (#8361).';

CREATE TRIGGER restriction_withdrawn AFTER INSERT OR UPDATE ON restriction
    FOR EACH ROW EXECUTE FUNCTION withdrawal_noted('restriction', 'ehr_id', 'id');
CREATE TRIGGER ehr_objection_withdrawn
    AFTER UPDATE OF research_objected_at, research_objection_ground ON ehr
    FOR EACH ROW WHEN (OLD.research_objected_at IS DISTINCT FROM NEW.research_objected_at
        OR OLD.research_objection_ground IS DISTINCT FROM NEW.research_objection_ground)
    EXECUTE FUNCTION withdrawal_noted('research_objection', 'id', '');
-- RM ehr master04 §EHR Status: is_queryable takes an EHR out of population
-- queries, is_modifiable closes its contents, and the subject says whose record
-- it is, so a corrected one ends the access of who it named before.
CREATE TRIGGER ehr_status_withdrawn
    AFTER UPDATE OF is_queryable, is_modifiable, subject_id, subject_namespace ON ehr
    FOR EACH ROW WHEN (OLD.is_queryable <> NEW.is_queryable
        OR OLD.is_modifiable <> NEW.is_modifiable
        OR (OLD.subject_id, OLD.subject_namespace)
           IS DISTINCT FROM (NEW.subject_id, NEW.subject_namespace))
    EXECUTE FUNCTION withdrawal_noted('ehr_status', 'id', '');
CREATE TRIGGER policy_register_withdrawn AFTER INSERT OR UPDATE ON policy_register
    FOR EACH ROW EXECUTE FUNCTION withdrawal_noted('access_policy', '', '');
CREATE TRIGGER access_policy_version_withdrawn AFTER INSERT ON access_policy_version
    FOR EACH ROW EXECUTE FUNCTION withdrawal_noted('access_policy', '', '');

-- The register of deleted EHRs is the note of an erasure: the statement that
-- deletes an EHR writes its row, and the server that copies takes the row up in
-- withdrawal. A deletion of before this migration is no act to copy, and the
-- constant default rewrites no row (PostgreSQL ALTER TABLE, ADD COLUMN).
ALTER TABLE ehr_deletion ADD COLUMN journaled boolean NOT NULL DEFAULT true;
ALTER TABLE ehr_deletion ALTER COLUMN journaled SET DEFAULT false;
-- What names the act in the journal: random, and in the backup too, so a restored
-- store names it the same and nobody can compute it from the EHR's id. A row of
-- before has none.
ALTER TABLE ehr_deletion ADD COLUMN journal_id uuid;
ALTER TABLE ehr_deletion ALTER COLUMN journal_id SET DEFAULT gen_random_uuid();
COMMENT ON COLUMN ehr_deletion.journal_id IS 'The random name of the erasure in the journal outside the database (#8361).';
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
        INSERT INTO withdrawal (kind, ehr_id, object_id)
        SELECT 'access_settings', r.ehr_id, r.vo_id FROM act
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
COMMENT ON FUNCTION access_settings_notify() IS 'Notifies every replica of a changed settings row and notes the change in withdrawal; refuses it while the journal cannot be written (#8361).';
