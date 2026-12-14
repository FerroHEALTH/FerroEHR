-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: each access-log entry is written once, with its search tokens and
-- its search indexes, and the index copy is gone (#7552).
--
-- The writer renders each indexed entry's ITI-81 search tokens and the
-- intake statement stores their ids on the entry's own row
-- (search_tokens), so the search reads access_log_entry through its own
-- indexes: every committed entry is searchable from its commit. The search
-- index of #6319 (access_log_index, its cursor, the frontier's copy and the
-- trigger that kept it equal to the entry) is dropped. The tokens of an
-- entry written before this file are taken from its index row; an entry past
-- the index's cursor keeps only its request and resource keys. No
-- installation runs v6 in production, so no entry is rendered again here.
--
-- The GIN index takes each entry into its pending list and the chainer's
-- frontier round merges the list (audit.access_log_clean_pending), so no
-- request merges it (PostgreSQL 18, "GIN Fast Update Technique").
--
-- No openEHR spec governs audit storage: our own design.

ALTER TABLE audit.access_log_entry ADD COLUMN search_tokens integer[] STORAGE MAIN;
COMMENT ON COLUMN audit.access_log_entry.search_tokens IS
    'The ids of the ITI-81 search tokens of the entry''s projection, or of their shared set negated, which the writer renders and the intake statement resolves (audit.search_tokens_of); NULL when the entry is not indexed and on a tombstone.';

DROP TRIGGER access_log_entry_indexed ON audit.access_log_entry;
DROP FUNCTION audit.access_log_entry_indexed();
ALTER TABLE audit.access_log_entry DISABLE TRIGGER access_log_entry_tombstone_only;
UPDATE audit.access_log_entry e
   SET search_tokens = coalesce(i.search_tokens, '{}')
  FROM audit.access_log_index i
 WHERE i.entry_id = e.id AND e.render_policy_id IS NOT NULL;
UPDATE audit.access_log_entry e
   SET search_tokens = '{}'
 WHERE e.render_policy_id IS NOT NULL AND e.search_tokens IS NULL;
ALTER TABLE audit.access_log_entry ENABLE TRIGGER access_log_entry_tombstone_only;

ALTER TABLE audit.access_log_entry DROP CONSTRAINT ck_access_log_entry_index;
ALTER TABLE audit.access_log_entry ADD CONSTRAINT ck_access_log_entry_index
    CHECK ((render_policy_id IS NULL) = (event_action IS NULL)
           AND (render_policy_id IS NULL) = (event_outcome IS NULL)
           AND (render_policy_id IS NULL) = (search_tokens IS NULL)
           AND (render_policy_id IS NOT NULL
                OR num_nonnulls(principal, patient_id, resource_id, request_id,
                                client_ip, classified_ehr_id) = 0)
           AND (render_policy_id IS NULL OR record_type = 'ACCESS_LOG_ENTRY'));

CREATE OR REPLACE FUNCTION audit.access_log_entry_tombstone_only() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    NEW := audit.access_log_entry_derive(NEW);
    IF OLD.record_type <> 'ACCESS_LOG_ENTRY'
       OR NEW.record_type IS DISTINCT FROM 'ACCESS_LOG_TOMBSTONE'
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
    NEW.classified_ehr_id := NULL;
    NEW.render_policy_id := NULL;
    NEW.search_tokens := NULL;
    RETURN NEW;
END;
$$;

-- The ITI-81 index keys of a record: audit.search_keys of its search tokens,
-- request id and resource id, and the keys of its caller (column 3) and of
-- its accessing party (column 4), so the GIN index answers the agent and
-- party filters an equality reads, with no B-tree of their own.
CREATE FUNCTION audit.record_keys(p_tokens integer[], p_request_id text, p_resource_id text,
                                  p_principal text, p_party_id text)
    RETURNS bigint[]
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$
    SELECT audit.search_keys(p_tokens, p_request_id, p_resource_id)
           || audit.search_key(3, p_principal) || audit.search_key(4, p_party_id)
$$;
COMMENT ON FUNCTION audit.record_keys(integer[], text, text, text, text) IS
    'The ITI-81 index keys of a record: audit.search_keys of its tokens, request id and resource id, and audit.search_key of its principal (3) and of its accessing party (4).';

DROP INDEX audit.ix_audit_event_search_tokens;
CREATE INDEX ix_audit_event_search_tokens ON audit.audit_event
    USING gin (audit.record_keys(search_tokens, request_id, resource_id, principal, NULL::text))
    WITH (fastupdate = on, gin_pending_list_limit = 512);

-- Each index serves a read (#6202, #6319): ehr the person's trail and an AQL
-- condition on the EHR; time the ITI-81 page and total and the trail across
-- EHRs; retain_until the retention sweep and the shared-part collection;
-- patient the ITI-81 patient, newest first; the GIN index the ITI-81 token
-- parameters, address, agent, entity and an entity.identifier answered from
-- the request or resource id, the party filter of the ITS-REST log and an
-- AQL condition on the accessing party.
CREATE INDEX ix_access_log_entry_ehr ON audit.access_log_entry (ehr_id, time_recorded, id)
    WHERE ehr_id IS NOT NULL;
CREATE INDEX ix_access_log_entry_time ON audit.access_log_entry (time_recorded)
    INCLUDE (render_policy_id, id);
CREATE INDEX ix_access_log_entry_retain_until ON audit.access_log_entry (retain_until)
    WHERE retain_until IS NOT NULL;
CREATE INDEX ix_access_log_entry_patient ON audit.access_log_entry (patient_id, time_recorded)
    WHERE patient_id IS NOT NULL;
CREATE INDEX ix_access_log_entry_search_keys ON audit.access_log_entry
    USING gin (audit.record_keys(search_tokens, request_id, resource_id, principal, party_id))
    WITH (fastupdate = on, gin_pending_list_limit = 16384);

-- Merges the GIN pending list of the entries' search keys into the index:
-- the chainer's frontier round calls it, so no request merges it. SECURITY
-- DEFINER, since gin_clean_pending_list is the index owner's.
CREATE FUNCTION audit.access_log_clean_pending() RETURNS bigint
    LANGUAGE sql VOLATILE SECURITY DEFINER
    SET search_path = audit, pg_catalog
    AS $$
    SELECT pg_catalog.gin_clean_pending_list('audit.ix_access_log_entry_search_keys'::pg_catalog.regclass)
$$;
COMMENT ON FUNCTION audit.access_log_clean_pending() IS
    'Merges the pending list of the access-log entries'' GIN search index and returns the pages it removed; the frontier round calls it, so no intake statement merges the list.';

-- The entries no write holds, as every reader of the log reads them; an
-- entry is named by its id.
CREATE OR REPLACE VIEW audit.access_log_record AS
    SELECT e.id AS chain_seq, e.record_type, e.uid, e.time_recorded, e.content, e.form,
           e.content_digest, e.ehr_id, e.party_id,
           e.retain_until, e.time_removed, e.fold_after, e.action_terminology, e.action_code,
           e.result_terminology, e.result_code, e.shared, e.event_action, e.event_outcome,
           e.principal, e.patient_id, e.resource_id, e.request_id, e.client_ip,
           e.classified_ehr_id, e.search_tokens, e.render_policy_id, e.id AS entry_id
      FROM audit.access_log_entry e
     WHERE NOT EXISTS (SELECT 1 FROM audit.access_log_hold h WHERE h.entry_id = e.id);
COMMENT ON VIEW audit.access_log_record IS
    'The openEHR access log (draft org.openehr.rm.access_log 0.1.0): every ACCESS_LOG_ENTRY or ACCESS_LOG_TOMBSTONE no write holds, named by its id. Every reader of the log reads it here.';

CREATE OR REPLACE VIEW audit.system_search AS
    SELECT e.seq AS chain_seq, e.recorded_at, e.stored_at, e.action, e.outcome, e.principal,
           e.patient_id, e.resource_id, e.request_id, e.client_ip, e.ehr_id, e.search_tokens,
           audit.record_keys(e.search_tokens, e.request_id, e.resource_id, e.principal, NULL::text) AS search_keys,
           'system'::text AS chain, e.id AS event_id
      FROM audit.audit_event e
     WHERE NOT EXISTS (SELECT 1 FROM audit.audit_event_hold h WHERE h.seq = e.seq);

CREATE OR REPLACE VIEW audit.audit_record AS
    SELECT e.seq AS chain_seq, e.recorded_at, e.stored_at, e.action, e.outcome, e.operation,
           e.principal, e.patient_id, e.resource_class, e.resource_id,
           e.client_ip, e.token_id, e.domain, e.purpose, e.legal_basis, e.result_count,
           e.request_id, e.roles, e.origins, e.origin_count, e.category_map_digest,
           e.acting_mode, e.assurance_level, e.assurance_value, e.professional_id,
           e.justification, e.permit, e.issuer, e.client_id, e.ehr_id,
           e.subject_namespace, e.subject_lookup_failed, e.review, e.category_content,
           e.render_policy, e.token_attributes, e.search_tokens,
           audit.record_keys(e.search_tokens, e.request_id, e.resource_id, e.principal, NULL::text) AS search_keys,
           NULL::text AS row_part, NULL::text AS shared_part, NULL::text AS entry_type,
           NULL::uuid AS entry_uid, NULL::uuid AS entry_ehr, NULL::smallint AS stored_form,
           NULL::bytea AS shared_digest,
           'system'::text AS chain
      FROM audit.audit_event e
     WHERE NOT EXISTS (SELECT 1 FROM audit.audit_event_hold h WHERE h.seq = e.seq)
    UNION ALL
    SELECT r.chain_seq, r.time_recorded, r.time_recorded, r.event_action, r.event_outcome, NULL::text,
           r.principal, r.patient_id, NULL::text, r.resource_id,
           r.client_ip, NULL::text, NULL::text, NULL::text, NULL::text, NULL::bigint,
           r.request_id, NULL::jsonb, NULL::jsonb, NULL::bigint, NULL::text,
           NULL::text, NULL::text, NULL::text, NULL::text,
           NULL::jsonb, NULL::text, NULL::text, NULL::text, r.classified_ehr_id,
           NULL::text, false, NULL::text, NULL::jsonb,
           p.digest, NULL::jsonb, r.search_tokens,
           audit.record_keys(r.search_tokens, r.request_id, r.resource_id, r.principal, r.party_id),
           r.content, sh.content, r.record_type, r.uid, r.ehr_id, r.form,
           r.shared,
           'access_log'::text
      FROM audit.access_log_record r
      JOIN audit.audit_render_policy p ON p.id = r.render_policy_id
      LEFT JOIN audit.access_log_shared sh ON sh.digest = r.shared;

CREATE OR REPLACE VIEW audit.access_log_by_key AS
    SELECT e.id AS chain_seq, e.time_recorded AS recorded_at, e.time_recorded AS stored_at,
           e.event_action AS action, e.event_outcome AS outcome, NULL::text AS operation,
           e.principal, e.patient_id, NULL::text AS resource_class, e.resource_id,
           e.client_ip, NULL::text AS token_id, NULL::text AS domain, NULL::text AS purpose,
           NULL::text AS legal_basis, NULL::bigint AS result_count,
           e.request_id, NULL::jsonb AS roles, NULL::jsonb AS origins,
           NULL::bigint AS origin_count, NULL::text AS category_map_digest,
           NULL::text AS acting_mode, NULL::text AS assurance_level,
           NULL::text AS assurance_value, NULL::text AS professional_id,
           NULL::jsonb AS justification, NULL::text AS permit, NULL::text AS issuer,
           NULL::text AS client_id, e.classified_ehr_id AS ehr_id,
           NULL::text AS subject_namespace, false AS subject_lookup_failed,
           NULL::text AS review, NULL::jsonb AS category_content,
           p.digest AS render_policy, NULL::jsonb AS token_attributes, e.search_tokens,
           audit.record_keys(e.search_tokens, e.request_id, e.resource_id, e.principal, e.party_id)
               AS search_keys,
           e.content AS row_part, sh.content AS shared_part, e.record_type AS entry_type,
           e.uid AS entry_uid, e.ehr_id AS entry_ehr, e.form AS stored_form,
           e.shared AS shared_digest, 'access_log'::text AS chain
      FROM audit.access_log_entry e
      JOIN audit.audit_render_policy p ON p.id = e.render_policy_id
      LEFT JOIN audit.access_log_shared sh ON sh.digest = e.shared;

-- The ITI-81 index of the access-log entries no write holds: what the search
-- filters on, read from each entry's row. The holds' ids are read once into
-- an array (#7166).
DROP FUNCTION audit.access_log_search(bigint);
CREATE FUNCTION audit.access_log_search()
    RETURNS TABLE (chain_seq bigint, recorded_at timestamptz, action text, outcome smallint,
                   principal text, patient_id text, resource_id text, request_id text,
                   client_ip text, ehr_id text, search_tokens integer[], search_keys bigint[],
                   entry_id bigint)
    LANGUAGE sql STABLE PARALLEL SAFE
    AS $$
    SELECT e.id, e.time_recorded, e.event_action, e.event_outcome, e.principal,
           e.patient_id, e.resource_id, e.request_id, e.client_ip, e.classified_ehr_id,
           e.search_tokens,
           audit.record_keys(e.search_tokens, e.request_id, e.resource_id, e.principal, e.party_id),
           e.id
      FROM audit.access_log_entry e
     WHERE e.render_policy_id IS NOT NULL
       AND NOT e.id = ANY (ARRAY(SELECT h.entry_id FROM audit.access_log_hold h))
$$;
COMMENT ON FUNCTION audit.access_log_search() IS
    'The ITI-81 index of the access-log entries no write holds: what the search filters on, read from each entry''s row, and the entry''s id, which names it. A tombstone is not in it.';

CREATE OR REPLACE FUNCTION audit.access_log_shared_collect(p_today date, p_limit integer) RETURNS bigint
    LANGUAGE sql VOLATILE SECURITY DEFINER
    SET search_path = audit, pg_catalog
    AS $$
    WITH due AS (
        SELECT s.digest, s.retain_until
          FROM audit.access_log_shared s
         WHERE s.retain_until < least(p_today, current_date) - 1
         ORDER BY s.retain_until, s.digest
         LIMIT greatest(p_limit, 0)
           FOR UPDATE SKIP LOCKED
    ),
    gone AS (
        DELETE FROM audit.access_log_shared s
         USING due d
         WHERE s.digest = d.digest
           AND NOT EXISTS (SELECT 1 FROM audit.access_log_entry e
                            WHERE e.retain_until <= d.retain_until AND e.shared = d.digest)
        RETURNING 1
    )
    SELECT count(*) FROM gone
$$;

CREATE OR REPLACE FUNCTION audit.audit_search_token_reject_change() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND coalesce(current_setting('ferroehr.audit_reaping', true), 'off') = 'on'
       AND NOT EXISTS (SELECT 1 FROM audit.audit_event e
                        WHERE audit.record_keys(e.search_tokens, e.request_id, e.resource_id,
                                                e.principal, NULL::text)
                              @> ARRAY[OLD.id::bigint])
       AND NOT EXISTS (SELECT 1 FROM audit.access_log_entry e
                        WHERE audit.record_keys(e.search_tokens, e.request_id, e.resource_id,
                                                e.principal, e.party_id)
                              @> ARRAY[OLD.id::bigint])
       AND NOT EXISTS (SELECT 1 FROM audit.audit_search_set s
                        WHERE s.tokens @> ARRAY[OLD.id]) THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'audit.audit_search_token is append-only: a token is deleted only by retention, once no record and no search set names it (token %)', OLD.id
        USING ERRCODE = 'restrict_violation';
END;
$$;

CREATE OR REPLACE FUNCTION audit.release_search_tokens(p_tokens integer[]) RETURNS bigint
    LANGUAGE plpgsql VOLATILE
    SET search_path = audit, pg_catalog
    AS $$
DECLARE
    v_released bigint;
BEGIN
    -- The generation moves first, under its row's lock, which waits for every
    -- intake statement naming token ids it holds in memory (#7552), so a
    -- later one names the new generation or is refused.
    IF cardinality(coalesce(p_tokens, '{}')) > 0 THEN
        UPDATE audit.audit_search_token_generation SET generation = generation + 1
         WHERE singleton;
    END IF;
    WITH released AS (
        DELETE FROM audit.audit_search_token t
         WHERE t.id = ANY (coalesce(p_tokens, '{}'))
           AND NOT EXISTS (SELECT 1 FROM audit.audit_event e
                            WHERE audit.record_keys(e.search_tokens, e.request_id, e.resource_id,
                                                    e.principal, NULL::text)
                                  @> ARRAY[t.id::bigint])
           AND NOT EXISTS (SELECT 1 FROM audit.access_log_entry e
                            WHERE audit.record_keys(e.search_tokens, e.request_id, e.resource_id,
                                                    e.principal, e.party_id)
                                  @> ARRAY[t.id::bigint])
           AND NOT EXISTS (SELECT 1 FROM audit.audit_search_set s
                            WHERE s.tokens @> ARRAY[t.id])
        RETURNING 1
    )
    SELECT count(*) INTO v_released FROM released;
    RETURN v_released;
END;
$$;

DROP TABLE audit.access_log_index;
DROP TABLE audit.access_log_index_state;

REVOKE ALL ON FUNCTION audit.access_log_search(), audit.access_log_clean_pending() FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT EXECUTE ON FUNCTION audit.access_log_search()
            TO ferroehr_clinical, ferroehr_clinical_reader;
        GRANT EXECUTE ON FUNCTION audit.access_log_clean_pending() TO ferroehr_clinical;
        -- The intake reads the token generation FOR SHARE, which asks an UPDATE grant on a
        -- column; singleton cannot change (ck_audit_search_token_generation_singleton).
        GRANT UPDATE (singleton) ON audit.audit_search_token_generation TO ferroehr_clinical;
    ELSE
        RAISE NOTICE 'the runtime roles do not exist: the grants of the access log''s search are skipped';
    END IF;
END;
$$;
