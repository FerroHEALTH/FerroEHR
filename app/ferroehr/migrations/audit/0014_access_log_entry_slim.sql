-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: an access-log entry's row keeps no column another one decides (#7634).
--
-- A read answers only once its entry is durable, so each byte of the row is
-- flushed before the response. Three columns repeat what the row already
-- holds and go:
--   - record_type: an entry is a tombstone exactly when time_removed is set
--     (the CHECK ck_access_log_entry_removed held them equal);
--   - classified_ehr_id: the text of ehr_id whenever the access was
--     classified, which the boolean classified now says;
--   - the coded action and result, four texts that repeat across every
--     entry: one coding key into audit.access_log_coding, a digest of the
--     four texts, so concurrent writers of a new pair need no id from each
--     other.
-- Every view and function keeps its columns, names, types and values, so no
-- reader changes, and the verifier still compares each column the content
-- decides against the content.
--
-- toast_tuple_target = 128 (0004_baseline_access_log.sql) compresses nothing
-- here: PostgreSQL reaches the TOAST code only for a row above
-- TOAST_TUPLE_THRESHOLD, about 2 kB, and the target applies once it does
-- (PostgreSQL 19 docs, "TOAST"). An entry row is stored raw.
--
-- No openEHR spec governs audit storage: our own design.

-- The key of a coded action and result: the first 8 bytes of the SHA-256 of
-- the four texts, each written as its length, a colon and itself, or `-`
-- when absent, one to a line, as UTF-8 (decode of the text with each
-- backslash doubled); NULL when all four are absent. Its body is immutable
-- and names every object by its schema, so the planner inlines it into the
-- intake statement and it runs as no statement of its own.
CREATE FUNCTION audit.access_log_coding_key(p_action_terminology text, p_action_code text,
                                            p_result_terminology text, p_result_code text)
    RETURNS bigint
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$
    SELECT CASE WHEN pg_catalog.num_nonnulls(p_action_terminology, p_action_code,
                                             p_result_terminology, p_result_code)
                     OPERATOR(pg_catalog.=) 0 THEN NULL::bigint
                ELSE (('x' OPERATOR(pg_catalog.||) pg_catalog.left(pg_catalog.encode(
                          pg_catalog.sha256(pg_catalog.decode(pg_catalog.replace(
                              coalesce(pg_catalog.length(p_action_terminology)::pg_catalog.text
                                       OPERATOR(pg_catalog.||) ':'
                                       OPERATOR(pg_catalog.||) p_action_terminology, '-')
                              OPERATOR(pg_catalog.||) E'\n' OPERATOR(pg_catalog.||)
                              coalesce(pg_catalog.length(p_action_code)::pg_catalog.text
                                       OPERATOR(pg_catalog.||) ':'
                                       OPERATOR(pg_catalog.||) p_action_code, '-')
                              OPERATOR(pg_catalog.||) E'\n' OPERATOR(pg_catalog.||)
                              coalesce(pg_catalog.length(p_result_terminology)::pg_catalog.text
                                       OPERATOR(pg_catalog.||) ':'
                                       OPERATOR(pg_catalog.||) p_result_terminology, '-')
                              OPERATOR(pg_catalog.||) E'\n' OPERATOR(pg_catalog.||)
                              coalesce(pg_catalog.length(p_result_code)::pg_catalog.text
                                       OPERATOR(pg_catalog.||) ':'
                                       OPERATOR(pg_catalog.||) p_result_code, '-'),
                              E'\\', E'\\\\'), 'escape')), 'hex'), 16))
                      ::pg_catalog.bit(64))::bigint END
$$;

CREATE TABLE audit.access_log_coding (
    key                bigint NOT NULL,
    action_terminology text,
    action_code        text,
    result_terminology text,
    result_code        text,
    CONSTRAINT pk_access_log_coding PRIMARY KEY (key),
    CONSTRAINT ck_access_log_coding_key
        CHECK (key = audit.access_log_coding_key(action_terminology, action_code,
                                                 result_terminology, result_code))
);
COMMENT ON TABLE audit.access_log_coding IS
    'The coded action and result of access-log entries, each pair once under its key (audit.access_log_coding_key); an entry names its pair by key. Append-only.';

CREATE FUNCTION audit.access_log_coding_unchanged() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    RAISE EXCEPTION 'audit.access_log_coding is append-only: an entry names its coding by id'
        USING ERRCODE = 'restrict_violation';
END;
$$;
CREATE TRIGGER access_log_coding_unchanged
    BEFORE UPDATE OR DELETE ON audit.access_log_coding
    FOR EACH ROW EXECUTE FUNCTION audit.access_log_coding_unchanged();
CREATE TRIGGER access_log_coding_untruncated
    BEFORE TRUNCATE ON audit.access_log_coding
    FOR EACH STATEMENT EXECUTE FUNCTION audit.access_log_coding_unchanged();

-- Refuses an entry whose classified EHR is not its own.
CREATE FUNCTION audit.access_log_intake_classified_elsewhere() RETURNS boolean
    LANGUAGE plpgsql
    AS $$
BEGIN
    RAISE EXCEPTION 'an access-log entry names a classified EHR other than its own'
        USING ERRCODE = 'check_violation';
END;
$$;

ALTER TABLE audit.access_log_entry ADD COLUMN coding bigint;
ALTER TABLE audit.access_log_entry ADD COLUMN classified boolean NOT NULL DEFAULT false;
COMMENT ON COLUMN audit.access_log_entry.coding IS
    'The audit.access_log_coding key of the entry''s action.defining_code and outcome.result.defining_code, derived from content; NULL on a tombstone.';
COMMENT ON COLUMN audit.access_log_entry.classified IS
    'Whether the access was classified, so its EHDS access record names its EHR (ehr_id); false for every other entry.';

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM audit.access_log_entry
                WHERE classified_ehr_id IS NOT NULL
                  AND classified_ehr_id IS DISTINCT FROM ehr_id::text) THEN
        RAISE EXCEPTION 'an access-log entry names a classified EHR other than its own';
    END IF;
END;
$$;
INSERT INTO audit.access_log_coding
       (key, action_terminology, action_code, result_terminology, result_code)
SELECT DISTINCT audit.access_log_coding_key(action_terminology, action_code,
                                            result_terminology, result_code),
       action_terminology, action_code, result_terminology, result_code
  FROM audit.access_log_entry
 WHERE num_nonnulls(action_terminology, action_code, result_terminology, result_code) > 0
 ORDER BY 1;
ALTER TABLE audit.access_log_entry DISABLE TRIGGER access_log_entry_tombstone_only;
UPDATE audit.access_log_entry
   SET coding = audit.access_log_coding_key(action_terminology, action_code,
                                            result_terminology, result_code),
       classified = classified_ehr_id IS NOT NULL;
ALTER TABLE audit.access_log_entry ENABLE TRIGGER access_log_entry_tombstone_only;

CREATE OR REPLACE VIEW audit.access_log_record AS
 SELECT e.id AS chain_seq,
    CASE WHEN e.time_removed IS NULL THEN 'ACCESS_LOG_ENTRY' ELSE 'ACCESS_LOG_TOMBSTONE' END
        AS record_type,
    e.uid,
    e.time_recorded,
    e.content,
    e.form,
    e.content_digest,
    e.ehr_id,
    e.party_id,
    e.retain_until,
    e.time_removed,
    e.fold_after,
    (SELECT c.action_terminology FROM audit.access_log_coding c WHERE c.key = e.coding)
        AS action_terminology,
    (SELECT c.action_code FROM audit.access_log_coding c WHERE c.key = e.coding) AS action_code,
    (SELECT c.result_terminology FROM audit.access_log_coding c WHERE c.key = e.coding)
        AS result_terminology,
    (SELECT c.result_code FROM audit.access_log_coding c WHERE c.key = e.coding) AS result_code,
    e.shared,
    e.event_action,
    e.event_outcome,
    e.principal,
    e.patient_id,
    e.resource_id,
    e.request_id,
    e.client_ip,
    CASE WHEN e.classified THEN e.ehr_id::text END AS classified_ehr_id,
    e.search_tokens,
    e.render_policy_id,
    e.id AS entry_id
   FROM audit.access_log_entry e
  WHERE NOT EXISTS (SELECT 1 FROM audit.access_log_hold h WHERE h.entry_id = e.id);

CREATE OR REPLACE VIEW audit.access_log_by_key AS
 SELECT e.id AS chain_seq,
    e.time_recorded AS recorded_at,
    e.time_recorded AS stored_at,
    e.event_action AS action,
    e.event_outcome AS outcome,
    NULL::text AS operation,
    e.principal,
    e.patient_id,
    NULL::text AS resource_class,
    e.resource_id,
    e.client_ip,
    NULL::text AS token_id,
    NULL::text AS domain,
    NULL::text AS purpose,
    NULL::text AS legal_basis,
    NULL::bigint AS result_count,
    e.request_id,
    NULL::jsonb AS roles,
    NULL::jsonb AS origins,
    NULL::bigint AS origin_count,
    NULL::text AS category_map_digest,
    NULL::text AS acting_mode,
    NULL::text AS assurance_level,
    NULL::text AS assurance_value,
    NULL::text AS professional_id,
    NULL::jsonb AS justification,
    NULL::text AS permit,
    NULL::text AS issuer,
    NULL::text AS client_id,
    CASE WHEN e.classified THEN e.ehr_id::text END AS ehr_id,
    NULL::text AS subject_namespace,
    false AS subject_lookup_failed,
    NULL::text AS review,
    NULL::jsonb AS category_content,
    p.digest AS render_policy,
    NULL::jsonb AS token_attributes,
    e.search_tokens,
    audit.record_keys(e.search_tokens, e.request_id, e.resource_id, e.principal, e.party_id)
        AS search_keys,
    e.content AS row_part,
    sh.content AS shared_part,
    CASE WHEN e.time_removed IS NULL THEN 'ACCESS_LOG_ENTRY' ELSE 'ACCESS_LOG_TOMBSTONE' END
        AS entry_type,
    e.uid AS entry_uid,
    e.ehr_id AS entry_ehr,
    e.form AS stored_form,
    e.shared AS shared_digest,
    'access_log'::text AS chain
   FROM audit.access_log_entry e
   JOIN audit.audit_render_policy p ON p.id = e.render_policy_id
   LEFT JOIN audit.access_log_shared sh ON sh.digest = e.shared;

CREATE OR REPLACE FUNCTION audit.access_log_search()
    RETURNS TABLE (chain_seq bigint, recorded_at timestamptz, action text, outcome smallint,
                   principal text, patient_id text, resource_id text, request_id text,
                   client_ip text, ehr_id text, search_tokens integer[], search_keys bigint[],
                   entry_id bigint)
    LANGUAGE sql STABLE PARALLEL SAFE
    AS $$
    SELECT e.id, e.time_recorded, e.event_action, e.event_outcome, e.principal,
           e.patient_id, e.resource_id, e.request_id, e.client_ip,
           CASE WHEN e.classified THEN e.ehr_id::text END,
           e.search_tokens,
           audit.record_keys(e.search_tokens, e.request_id, e.resource_id, e.principal, e.party_id),
           e.id
      FROM audit.access_log_entry e
     WHERE e.render_policy_id IS NOT NULL
       AND NOT e.id = ANY (ARRAY(SELECT h.entry_id FROM audit.access_log_hold h))
$$;

ALTER TABLE audit.access_log_entry DROP CONSTRAINT ck_access_log_entry_index;
ALTER TABLE audit.access_log_entry DROP CONSTRAINT ck_access_log_entry_removed;
ALTER TABLE audit.access_log_entry DROP CONSTRAINT ck_access_log_entry_type;
ALTER TABLE audit.access_log_entry
    DROP COLUMN record_type,
    DROP COLUMN action_terminology,
    DROP COLUMN action_code,
    DROP COLUMN result_terminology,
    DROP COLUMN result_code,
    DROP COLUMN classified_ehr_id;
ALTER TABLE audit.access_log_entry ADD CONSTRAINT ck_access_log_entry_index
    CHECK ((render_policy_id IS NULL) = (event_action IS NULL)
           AND (render_policy_id IS NULL) = (event_outcome IS NULL)
           AND (render_policy_id IS NULL) = (search_tokens IS NULL)
           AND (render_policy_id IS NOT NULL
                OR (num_nonnulls(principal, patient_id, resource_id, request_id, client_ip) = 0
                    AND NOT classified))
           AND (render_policy_id IS NULL OR time_removed IS NULL));
ALTER TABLE audit.access_log_entry ADD CONSTRAINT ck_access_log_entry_classified
    CHECK (NOT classified OR ehr_id IS NOT NULL);

CREATE OR REPLACE FUNCTION audit.access_log_entry_derive(p_row audit.access_log_entry)
    RETURNS audit.access_log_entry
    LANGUAGE plpgsql STABLE
    SET search_path = pg_catalog
    SET TimeZone = 'UTC'
    AS $$
DECLARE
    common text;
    doc    jsonb;
BEGIN
    IF p_row.shared IS NOT NULL THEN
        SELECT s.content INTO common FROM audit.access_log_shared s WHERE s.digest = p_row.shared;
    END IF;
    IF jsonb_typeof(p_row.content::jsonb) IS DISTINCT FROM 'object' THEN
        RAISE EXCEPTION 'an access-log record is stored as its canonical form without its link'
            USING ERRCODE = 'check_violation';
    END IF;
    -- An entry's row part leaves out _type; a tombstone's content keeps it.
    doc := audit.access_log_document(p_row.content, common, 'ACCESS_LOG_ENTRY', p_row.uid,
                                     p_row.time_recorded, p_row.ehr_id, p_row.request_id,
                                     p_row.resource_id);
    IF doc ? 'link' THEN
        RAISE EXCEPTION 'an access-log record is stored as its canonical form without its link'
            USING ERRCODE = 'check_violation';
    END IF;
    p_row.uid := (doc #>> '{uid,value}')::uuid;
    p_row.time_recorded := (doc #>> '{time_recorded,value}')::timestamptz;
    p_row.ehr_id := audit.access_log_canonical_uuid(doc #>> '{ehr_id,value}');
    p_row.coding := audit.access_log_coding_key(
        doc #>> '{action,defining_code,terminology_id,value}',
        doc #>> '{action,defining_code,code_string}',
        doc #>> '{outcome,result,defining_code,terminology_id,value}',
        doc #>> '{outcome,result,defining_code,code_string}');
    p_row.party_id := doc #>> '{accessor,party,external_ref,id,value}';
    p_row.retain_until := (doc #>> '{retention,retain_until,value}')::date;
    p_row.time_removed := (doc #>> '{time_removed,value}')::timestamptz;
    p_row.fold_after := p_row.time_removed + (p_row.time_removed - p_row.time_recorded);
    p_row.classified := coalesce(p_row.classified, false);
    IF (doc ->> '_type') IS DISTINCT FROM
       (CASE WHEN p_row.time_removed IS NULL THEN 'ACCESS_LOG_ENTRY' ELSE 'ACCESS_LOG_TOMBSTONE' END)
    THEN
        RAISE EXCEPTION 'an access-log record is an entry without time_removed or a tombstone with it'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN p_row;
END;
$$;

CREATE OR REPLACE FUNCTION audit.access_log_entry_tombstone_only() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    NEW := audit.access_log_entry_derive(NEW);
    IF OLD.time_removed IS NOT NULL
       OR NEW.time_removed IS NULL
       OR NEW.shared IS NOT NULL
       OR NEW.uid IS DISTINCT FROM OLD.uid
       OR NEW.content::jsonb ->> 'system_id' IS DISTINCT FROM OLD.content::jsonb ->> 'system_id'
       OR NEW.time_recorded IS DISTINCT FROM OLD.time_recorded
       OR NEW.form IS DISTINCT FROM OLD.form
       OR (NEW.id, NEW.content_digest) IS DISTINCT FROM (OLD.id, OLD.content_digest)
    THEN
        RAISE EXCEPTION
            'audit.access_log_entry is append-only: an entry is only replaced by its own tombstone (entry %)',
            OLD.id
            USING ERRCODE = 'restrict_violation';
    END IF;
    IF OLD.render_policy_id IS NOT NULL THEN
        PERFORM audit.delivery_park_undelivered('access_log', ARRAY[OLD.id], 'tombstoned');
    END IF;
    NEW.event_action := NULL;
    NEW.event_outcome := NULL;
    NEW.principal := NULL;
    NEW.patient_id := NULL;
    NEW.resource_id := NULL;
    NEW.request_id := NULL;
    NEW.client_ip := NULL;
    NEW.classified := false;
    NEW.render_policy_id := NULL;
    NEW.search_tokens := NULL;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION audit.access_log_entry_reject_removal() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND OLD.time_removed IS NOT NULL
       AND coalesce(current_setting('ferroehr.access_log_folding', true), 'off') = 'on'
    THEN
        RETURN OLD;
    END IF;
    IF TG_OP = 'DELETE'
       AND coalesce(current_setting('ferroehr.audit_discarding', true), 'off') = 'on'
       AND EXISTS (SELECT 1 FROM audit.access_log_hold h WHERE h.entry_id = OLD.id)
    THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'audit.access_log_entry is append-only: a record is replaced by its tombstone, and a tombstone leaves only by the fold into a gap'
        USING ERRCODE = 'restrict_violation';
END;
$$;

REVOKE ALL ON FUNCTION audit.access_log_coding_unchanged(),
                       audit.access_log_intake_classified_elsewhere() FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT SELECT, INSERT ON TABLE audit.access_log_coding TO ferroehr_clinical;
        GRANT SELECT ON TABLE audit.access_log_coding TO ferroehr_clinical_reader;
        GRANT EXECUTE ON FUNCTION audit.access_log_intake_classified_elsewhere()
            TO ferroehr_clinical;
    END IF;
END;
$$;
