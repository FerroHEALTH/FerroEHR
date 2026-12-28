-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: a commit keeps the text its sender stated beside a change type or a
-- lifecycle state (#8316).
--
-- AUDIT_DETAILS.change_type and ORIGINAL_VERSION.lifecycle_state are each a
-- DV_CODED_TEXT, whose value is the rubric of its code in the sender's own
-- language (RM data_types, DV_CODED_TEXT). openEHR publishes its rubrics in
-- five languages, so the code alone does not give the text back.
--
-- Each column holds the text only where it is not openEHR's English rubric, so
-- an ordinary commit writes a NULL. The columns are nullable and have no
-- default: no row is rewritten, and a version committed before this migration
-- reads as it did, with the English rubric.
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

ALTER TABLE commit_audit_facts ADD COLUMN change_type_text text;
COMMENT ON COLUMN commit_audit_facts.change_type_text IS 'AUDIT_DETAILS.change_type.value as the committer stated it, where it is not the English rubric of the code; NULL = that rubric (RM data_types, DV_CODED_TEXT).';

ALTER TABLE version ADD COLUMN lifecycle_state_text text;
COMMENT ON COLUMN version.lifecycle_state_text IS 'ORIGINAL_VERSION.lifecycle_state.value as the committer stated it, where it is not the English rubric of the code; NULL = that rubric (RM data_types, DV_CODED_TEXT).';

CREATE OR REPLACE VIEW commit_audit AS
    SELECT f.id, f.time_committed, s.system_id, f.change_type,
           coalesce(f.description, s.description) AS description,
           coalesce(f.committer, s.committer) AS committer, f.attestation,
           f.change_type_text
      FROM commit_audit_facts f
      LEFT JOIN LATERAL (SELECT p.system_id, p.description, p.committer
                           FROM commit_audit_shared p WHERE p.id = f.shared LIMIT 1) s ON true;
