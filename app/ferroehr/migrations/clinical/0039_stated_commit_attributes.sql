-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: a commit keeps every attribute its sender stated beside a change type or a
-- lifecycle state (#8567, #8623).
--
-- AUDIT_DETAILS.change_type and ORIGINAL_VERSION.lifecycle_state are each a
-- DV_CODED_TEXT, which admits mappings, formatting, hyperlink, language and
-- encoding (RM data_types, DV_TEXT) and a preferred_term of its code
-- (CODE_PHRASE).
--
-- The whole DV_CODED_TEXT is kept, and only where it states more than a code and a
-- text. A version keeps it in a column of its own, nullable and without a default,
-- so no row is rewritten. An audit keeps it in commit_audit_stated: a ninth column
-- would lengthen the header of every audit row by 8 bytes (PostgreSQL 18,
-- "Table Row Layout"). An audit with a row there has a change_type_text too, so a
-- reader of any other audit does not look there.
--
-- A transaction can have read the versions and ask for the audits next, or hold
-- the audits and ask for the versions, so no order of the two locks alone is safe
-- beside every write. The audits are locked first, with nothing else held. Each
-- of the five locks that follow is waited for 150 ms, together less than the one
-- second of PostgreSQL's deadlock_timeout; then the audits are given back and the
-- round starts again (PostgreSQL 18, §13.3.4 Deadlocks). A lock_timeout the
-- operator set bounds the first wait and ends the migration, which can be started
-- again.
--
-- Runs with search_path = clinical, ext, public.

DO $$
DECLARE
    stated text := current_setting('lock_timeout');
    audits_held boolean;
BEGIN
    LOOP
        audits_held := false;
        BEGIN
            LOCK TABLE commit_audit_facts IN ACCESS EXCLUSIVE MODE;
            audits_held := true;
            PERFORM set_config('lock_timeout', '150ms', true);
            LOCK TABLE version, commit_audit IN ACCESS EXCLUSIVE MODE;
            PERFORM set_config('lock_timeout', stated, true);
            EXIT;
        EXCEPTION WHEN lock_not_available THEN
            IF NOT audits_held THEN
                RAISE;
            END IF;
        END;
        PERFORM pg_sleep(0.1);
    END LOOP;
END;
$$;

-- No foreign key: each writer inserts the audit in the same transaction, and an
-- erasure deletes both in one statement.
CREATE TABLE commit_audit_stated (
    id          uuid NOT NULL,
    change_type jsonb COMPRESSION lz4 NOT NULL,
    CONSTRAINT pk_commit_audit_stated PRIMARY KEY (id)
);
COMMENT ON TABLE commit_audit_stated IS 'What a commit audit states beyond its commit_audit_facts row, a row only where there is something; its audit then has a change_type_text.';
COMMENT ON COLUMN commit_audit_stated.change_type IS 'AUDIT_DETAILS.change_type as the canonical DV_CODED_TEXT the committer stated, where it states more than a code and a text (RM data_types, DV_TEXT, CODE_PHRASE).';

-- It is STRICT around a body that is not, so PostgreSQL keeps it a call (PostgreSQL
-- wiki, "Inlining of SQL functions"): the view plans and opens commit_audit_stated
-- only for an audit that can have a row there.
CREATE FUNCTION commit_audit_change_type(audit uuid) RETURNS jsonb
    LANGUAGE sql STABLE STRICT PARALLEL SAFE
BEGIN ATOMIC
    SELECT s.change_type FROM commit_audit_stated s WHERE s.id = audit;
END;
COMMENT ON FUNCTION commit_audit_change_type(uuid) IS 'The whole DV_CODED_TEXT commit_audit_stated keeps of the audit; NULL where it keeps none. Our own design (#8567).';
REVOKE ALL ON FUNCTION commit_audit_change_type(audit uuid) FROM PUBLIC;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT EXECUTE ON FUNCTION commit_audit_change_type(audit uuid)
            TO ferroehr_clinical, ferroehr_clinical_reader;
    END IF;
END
$$;

ALTER TABLE version ADD COLUMN lifecycle_state_stated jsonb;
COMMENT ON COLUMN version.lifecycle_state_stated IS 'ORIGINAL_VERSION.lifecycle_state as the canonical DV_CODED_TEXT the committer stated, where it states more than a code and a text; NULL = it does not (RM data_types, DV_TEXT, CODE_PHRASE).';

CREATE OR REPLACE VIEW commit_audit AS
    SELECT f.id, f.time_committed, s.system_id, f.change_type,
           coalesce(f.description, s.description) AS description,
           coalesce(f.committer, s.committer) AS committer, f.attestation,
           f.change_type_text,
           CASE WHEN f.change_type_text IS NOT NULL
                THEN commit_audit_change_type(f.id) END AS change_type_stated
      FROM commit_audit_facts f
      LEFT JOIN LATERAL (SELECT p.system_id, p.description, p.committer
                           FROM commit_audit_shared p WHERE p.id = f.shared LIMIT 1) s ON true;
