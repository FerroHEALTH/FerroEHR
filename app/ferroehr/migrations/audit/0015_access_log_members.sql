-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: one access record per request, with a member per EHR it reached.
--
-- A request that reaches several EHRs writes one entry, which names no EHR,
-- and one member per EHR (EHDS Annex II 3.2, "every access event or group of
-- events"). A member keeps the EHR, the subject of care the drain found for
-- it and the member's content digest (access_log::member::Member::digest),
-- and nothing else: every reader renders it as its group's entry under the
-- member's uid, EHR and subject, so each person's trail, the ITI-81 search,
-- the export of one EHR and the deliveries read it as the access record of
-- that EHR (EHDS Art. 9(2)). A member is a record of the log: it takes its
-- position from the entries' own sequence after its group's, so the frontier,
-- the holds of its group, the seals, the verifier and the fold cover it as
-- they cover an entry. It changes only by its replacement with its own
-- tombstone, which keeps its digest, so an erasure ordered for one person
-- leaves the group and the other members as they were.
--
-- No openEHR spec governs audit storage: our own design.

CREATE TABLE audit.access_log_member (
    -- The member's position in the log, drawn from the entries' sequence
    -- after its group's.
    id                bigint      NOT NULL DEFAULT nextval('audit.access_log_entry_id_seq'::regclass),
    -- The position of the group's entry.
    entry_id          bigint      NOT NULL,
    ehr_id            uuid,
    subject           text        STORAGE MAIN,
    subject_namespace text        STORAGE MAIN,
    lookup_failed     boolean     NOT NULL DEFAULT false,
    content_digest    bytea       STORAGE MAIN NOT NULL,
    -- The ITI-81 keys of the member's rendering, as audit.record_keys of its
    -- search token ids and its group's request id, resource id, principal and
    -- party; NULL when its group is not indexed and on a tombstone.
    search_keys       bigint[]    STORAGE MAIN,
    -- A tombstone's canonical form, NULL on a member.
    tombstone         text        STORAGE MAIN,
    time_removed      timestamptz,
    fold_after        timestamptz,
    CONSTRAINT pk_access_log_member PRIMARY KEY (id),
    CONSTRAINT ck_access_log_member_after_group CHECK (id > entry_id),
    CONSTRAINT ck_access_log_member_digest CHECK (octet_length(content_digest) = 32),
    CONSTRAINT ck_access_log_member_removed
        CHECK ((tombstone IS NULL) = (time_removed IS NULL)
               AND (tombstone IS NULL) = (fold_after IS NULL)
               AND (tombstone IS NULL) = (ehr_id IS NOT NULL)
               AND (tombstone IS NULL
                    OR num_nonnulls(subject, subject_namespace, search_keys) = 0))
) WITH (toast_tuple_target = 128);
-- The person's trail, the export of one EHR and the AQL over the log read
-- the members of an EHR; the ITI-81 patient search reads them by subject and
-- its token parameters by their keys; every reader in time order and the
-- retention read the members of a group.
CREATE INDEX ix_access_log_member_ehr ON audit.access_log_member (ehr_id, id)
    WHERE ehr_id IS NOT NULL;
CREATE INDEX ix_access_log_member_subject ON audit.access_log_member (subject)
    WHERE subject IS NOT NULL;
CREATE INDEX ix_access_log_member_entry ON audit.access_log_member (entry_id);
CREATE INDEX ix_access_log_member_search_keys ON audit.access_log_member
    USING gin (search_keys) WITH (fastupdate = on, gin_pending_list_limit = 16384);
CREATE INDEX ix_access_log_member_fold_after ON audit.access_log_member (fold_after)
    WHERE fold_after IS NOT NULL;
COMMENT ON TABLE audit.access_log_member IS
    'The members of a grouped access record: one per EHR a request reached beside its one entry, each rendered as that entry under the member''s uid, EHR and subject; a record of the log at its own position, sealed, held, delivered and folded as an entry is. Append-only except the replacement of a member by its tombstone.';
COMMENT ON COLUMN audit.access_log_member.id IS
    'The member''s position in the log, drawn from audit.access_log_entry_id_seq after its group''s entry took its own, which the seals, the delivery cursors and the ITI-81 keys name it by.';
COMMENT ON COLUMN audit.access_log_member.entry_id IS
    'The position of the group''s entry in audit.access_log_entry.';
COMMENT ON COLUMN audit.access_log_member.ehr_id IS
    'The EHR the member records the access to; NULL on a tombstone.';
COMMENT ON COLUMN audit.access_log_member.subject IS
    'The subject of care of the EHR as the drain found it, for the ITI-81 search and the member''s access details; NULL on a tombstone and when none was found.';
COMMENT ON COLUMN audit.access_log_member.subject_namespace IS
    'The namespace of the subject''s id, when stored; NULL on a tombstone.';
COMMENT ON COLUMN audit.access_log_member.lookup_failed IS
    'Whether the drain could not look the subject up.';
COMMENT ON COLUMN audit.access_log_member.content_digest IS
    'The SHA-256 of the member''s facts (access_log::member::Member::digest): its group''s uid, its EHR, its subject and namespace and the lookup flag, computed by the writer; a tombstone keeps it, and its window''s seal covers it.';
COMMENT ON COLUMN audit.access_log_member.search_keys IS
    'The ITI-81 keys of the member''s rendering: audit.record_keys of the ids of its search tokens and its group''s request id, resource id, principal and party, written by the intake; NULL when its group is not indexed and on a tombstone.';
COMMENT ON COLUMN audit.access_log_member.tombstone IS
    'The canonical form of the ACCESS_LOG_TOMBSTONE that replaced the member; NULL on a member.';
COMMENT ON COLUMN audit.access_log_member.time_removed IS
    'A tombstone''s time_removed, derived from tombstone; NULL on a member.';
COMMENT ON COLUMN audit.access_log_member.fold_after IS
    'A tombstone''s end, derived from tombstone, after which it folds with its window; NULL on a member.';

-- A member changes only by its replacement with its own tombstone, which
-- keeps its position, its group and its digest.
CREATE FUNCTION audit.access_log_member_tombstone_only() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    IF OLD.tombstone IS NOT NULL
       OR NEW.tombstone IS NULL
       OR (NEW.tombstone::jsonb ->> '_type') IS DISTINCT FROM 'ACCESS_LOG_TOMBSTONE'
       OR (NEW.id, NEW.entry_id, NEW.content_digest)
          IS DISTINCT FROM (OLD.id, OLD.entry_id, OLD.content_digest)
       OR NEW.lookup_failed IS DISTINCT FROM OLD.lookup_failed
    THEN
        RAISE EXCEPTION
            'audit.access_log_member is append-only: a member is only replaced by its own tombstone (member %)',
            OLD.id
            USING ERRCODE = 'restrict_violation';
    END IF;
    NEW.ehr_id := NULL;
    NEW.subject := NULL;
    NEW.subject_namespace := NULL;
    NEW.search_keys := NULL;
    NEW.time_removed := (NEW.tombstone::jsonb #>> '{time_removed,value}')::timestamptz;
    NEW.fold_after := audit.access_log_tombstone_end(NEW.tombstone);
    RETURN NEW;
END;
$$;
CREATE TRIGGER access_log_member_tombstone_only
    BEFORE UPDATE ON audit.access_log_member
    FOR EACH ROW EXECUTE FUNCTION audit.access_log_member_tombstone_only();

-- A member leaves only as a tombstone of a folded window, or with its group
-- while the group is held under a reservation that never committed.
CREATE FUNCTION audit.access_log_member_reject_removal() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND OLD.tombstone IS NOT NULL
       AND coalesce(current_setting('ferroehr.access_log_folding', true), 'off') = 'on'
    THEN
        RETURN OLD;
    END IF;
    IF TG_OP = 'DELETE'
       AND coalesce(current_setting('ferroehr.audit_discarding', true), 'off') = 'on'
       AND EXISTS (SELECT 1 FROM audit.access_log_hold h WHERE h.entry_id = OLD.entry_id)
    THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'audit.access_log_member is append-only: a member is replaced by its tombstone, and a tombstone leaves only by the fold into a gap'
        USING ERRCODE = 'restrict_violation';
END;
$$;
CREATE TRIGGER access_log_member_reject_deletion
    BEFORE DELETE ON audit.access_log_member
    FOR EACH ROW EXECUTE FUNCTION audit.access_log_member_reject_removal();
CREATE TRIGGER access_log_member_reject_truncate
    BEFORE TRUNCATE ON audit.access_log_member
    FOR EACH STATEMENT EXECUTE FUNCTION audit.access_log_member_reject_removal();

-- Every record of the log at its position with its content digest, the
-- entries and the members, which the sealer reads its windows from.
CREATE VIEW audit.access_log_position AS
    SELECT e.id, e.content_digest FROM audit.access_log_entry e
    UNION ALL
    SELECT m.id, m.content_digest FROM audit.access_log_member m;
COMMENT ON VIEW audit.access_log_position IS
    'Each record of the access log, entry or member, at its position with its content digest, as the seals name them.';

-- The uid of the member at p_id of the group whose uid is p_group, as
-- access_log::member::uid writes it: a version 8 UUID holding the position
-- in its first 48 bits, the tag byte aa beside the variant, and the last
-- seven bytes of the group's uid.
CREATE FUNCTION audit.access_log_member_uid(p_group uuid, p_id bigint) RETURNS uuid
    LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
    AS $$
    SELECT (pg_catalog.lpad(pg_catalog.to_hex(p_id), 12, '0')
            OPERATOR(pg_catalog.||) '8000aa'
            OPERATOR(pg_catalog.||) pg_catalog.right(
                pg_catalog.replace(p_group::pg_catalog.text, '-', ''), 14))::pg_catalog.uuid
$$;
COMMENT ON FUNCTION audit.access_log_member_uid(uuid, bigint) IS
    'The uid of the member at p_id of the group whose entry''s uid is p_group (access_log::member::uid).';

-- The document of a member as access_log::member::Member::dressed renders
-- it, from p_doc, its group's document under the member's uid and EHR:
-- without the facts the group read from every EHR it reached (its items, the
-- delivered count, the security labels and the access details result count,
-- origin, origin count, category content, review and summary), with the
-- member's subject of care and lookup flag in its access details. The AQL
-- over the log reads a member's access details through it.
CREATE FUNCTION audit.access_log_member_document(p_doc jsonb, p_subject text,
                                                 p_namespace text, p_failed boolean)
    RETURNS jsonb
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$
    SELECT CASE WHEN p_doc OPERATOR(pg_catalog.->>) '_type' OPERATOR(pg_catalog.<>) 'ACCESS_LOG_ENTRY'
                THEN p_doc
           ELSE pg_catalog.jsonb_set(
                    (p_doc OPERATOR(pg_catalog.-) ARRAY['items', 'security_labels'])
                        #- '{outcome,delivered}',
                    '{other_details}',
                    coalesce(p_doc OPERATOR(pg_catalog.->) 'other_details', '{}'::jsonb)
                    OPERATOR(pg_catalog.||) pg_catalog.jsonb_build_object('items',
                        coalesce((SELECT pg_catalog.jsonb_agg(i.v ORDER BY i.code, i.n)
                                    FROM (SELECT x.v, x.v OPERATOR(pg_catalog.->>) 'archetype_node_id' AS code,
                                                 x.n
                                            FROM pg_catalog.jsonb_array_elements(
                                                     p_doc OPERATOR(pg_catalog.#>) '{other_details,items}')
                                                 WITH ORDINALITY AS x (v, n)
                                           WHERE NOT (x.v OPERATOR(pg_catalog.->>) 'archetype_node_id'
                                                      OPERATOR(pg_catalog.=) ANY (ARRAY['id22', 'id23',
                                                          'id27', 'id28', 'id29', 'id31', 'id38',
                                                          'id40']))
                                          UNION ALL
                                          SELECT pg_catalog.jsonb_build_object(
                                                     '_type', 'ELEMENT',
                                                     'name', pg_catalog.jsonb_build_object(
                                                         '_type', 'DV_TEXT', 'value', 'subject'),
                                                     'archetype_node_id', 'id22',
                                                     'value', pg_catalog.jsonb_strip_nulls(
                                                         pg_catalog.jsonb_build_object(
                                                             '_type', 'DV_IDENTIFIER',
                                                             'issuer', p_namespace,
                                                             'id', p_subject))),
                                                 'id22', 0::bigint
                                           WHERE p_subject IS NOT NULL
                                          UNION ALL
                                          SELECT pg_catalog.jsonb_build_object(
                                                     '_type', 'ELEMENT',
                                                     'name', pg_catalog.jsonb_build_object(
                                                         '_type', 'DV_TEXT',
                                                         'value', 'subject lookup failed'),
                                                     'archetype_node_id', 'id23',
                                                     'value', pg_catalog.jsonb_build_object(
                                                         '_type', 'DV_BOOLEAN', 'value', true)),
                                                 'id23', 0::bigint
                                           WHERE p_failed) AS i), '[]'::jsonb)),
                    true) END
$$;
COMMENT ON FUNCTION audit.access_log_member_document(jsonb, text, text, boolean) IS
    'The document of a member from its group''s document under the member''s uid and EHR, as access_log::member::Member::dressed renders it.';

-- Discards the records held under reservations that never committed, the
-- members of a held entry with it.
CREATE OR REPLACE FUNCTION audit.audit_intake_discard(p_ids uuid[]) RETURNS bigint
    LANGUAGE plpgsql VOLATILE SECURITY DEFINER
    SET search_path = audit, pg_catalog
    AS $$
DECLARE
    v_members bigint;
    v_entries bigint;
    v_others  bigint;
BEGIN
    PERFORM set_config('ferroehr.audit_discarding', 'on', true);
    WITH removed AS (
        DELETE FROM audit.access_log_member m
         USING audit.access_log_hold h
         WHERE h.entry_id = m.entry_id AND h.reserved_by = ANY (p_ids)
        RETURNING 1
    )
    SELECT count(*) INTO v_members FROM removed;
    WITH removed AS (
        DELETE FROM audit.access_log_entry e
         USING audit.access_log_hold h
         WHERE h.entry_id = e.id AND h.reserved_by = ANY (p_ids)
        RETURNING 1
    ),
    dropped AS (
        DELETE FROM audit.access_log_hold WHERE reserved_by = ANY (p_ids)
        RETURNING 1
    )
    SELECT count(*) INTO v_entries FROM removed, (SELECT count(*) FROM dropped) AS d;
    WITH removed AS (
        DELETE FROM audit.audit_event e
         USING audit.audit_event_hold h
         WHERE h.seq = e.seq AND h.reserved_by = ANY (p_ids)
        RETURNING 1
    ),
    dropped AS (
        DELETE FROM audit.audit_event_hold WHERE reserved_by = ANY (p_ids)
        RETURNING 1
    )
    SELECT count(*) INTO v_others FROM removed, (SELECT count(*) FROM dropped) AS d;
    PERFORM set_config('ferroehr.audit_discarding', 'off', true);
    RETURN v_members + v_entries + v_others;
END;
$$;

-- Removes the records of the sealed windows whose records, entries and
-- members, are all tombstones past their end, oldest window first, up to
-- p_limit windows, recording each as folded with the grounds its tombstones
-- named.
CREATE OR REPLACE FUNCTION audit.fold_access_log_tombstones(p_now timestamptz, p_limit integer)
    RETURNS TABLE (folded bigint, gaps bigint)
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    IF p_now IS NULL OR coalesce(p_limit, 0) < 1 THEN
        RETURN QUERY SELECT 0::bigint, 0::bigint;
        RETURN;
    END IF;
    PERFORM pg_advisory_xact_lock(hashtext('audit.access_log_seal_fold'), 0);
    PERFORM set_config('ferroehr.access_log_folding', 'on', true);
    RETURN QUERY
    WITH expired AS (
        (SELECT e.id, e.fold_after
           FROM audit.access_log_entry e
          WHERE e.fold_after <= p_now
          ORDER BY e.fold_after
          LIMIT p_limit * 64)
        UNION ALL
        (SELECT m.id, m.fold_after
           FROM audit.access_log_member m
          WHERE m.fold_after <= p_now
          ORDER BY m.fold_after
          LIMIT p_limit * 64)
    ),
    candidates AS (
        SELECT DISTINCT w.window_no, w.first_id, w.last_id, w.entries
          FROM expired x
         CROSS JOIN LATERAL (SELECT s.window_no, s.first_id, s.last_id, s.entries
                               FROM audit.access_log_seal s
                              WHERE s.last_id >= x.id
                              ORDER BY s.last_id LIMIT 1) AS w
         WHERE w.first_id <= x.id
    ),
    due AS (
        SELECT c.window_no, c.first_id, c.last_id
          FROM candidates c
         WHERE c.entries > 0
           AND NOT EXISTS (SELECT 1 FROM audit.access_log_seal_fold f
                            WHERE f.window_no = c.window_no)
           AND (SELECT count(*) FROM audit.access_log_entry e
                 WHERE e.id BETWEEN c.first_id AND c.last_id)
               + (SELECT count(*) FROM audit.access_log_member m
                   WHERE m.id BETWEEN c.first_id AND c.last_id) = c.entries
           AND NOT EXISTS (SELECT 1 FROM audit.access_log_entry e
                            WHERE e.id BETWEEN c.first_id AND c.last_id
                              AND (e.fold_after IS NULL OR e.fold_after > p_now))
           AND NOT EXISTS (SELECT 1 FROM audit.access_log_member m
                            WHERE m.id BETWEEN c.first_id AND c.last_id
                              AND (m.fold_after IS NULL OR m.fold_after > p_now))
         ORDER BY c.window_no
         LIMIT p_limit
    ),
    grounded AS (
        SELECT d.window_no,
               coalesce(jsonb_agg(DISTINCT g.ground ORDER BY g.ground)
                        FILTER (WHERE g.ground IS NOT NULL), '[]'::jsonb) AS grounds
          FROM due d
          LEFT JOIN (SELECT e.id, e.content FROM audit.access_log_entry e
                     UNION ALL
                     SELECT m.id, m.tombstone FROM audit.access_log_member m) AS r
                 ON r.id BETWEEN d.first_id AND d.last_id
          LEFT JOIN LATERAL jsonb_array_elements(r.content::jsonb -> 'grounds') AS g(ground) ON true
         GROUP BY d.window_no
    ),
    written AS (
        INSERT INTO audit.access_log_seal_fold (window_no, grounds, time_folded)
        SELECT g.window_no, g.grounds, p_now
          FROM grounded g
         WHERE jsonb_array_length(g.grounds) > 0
         ORDER BY g.window_no
        RETURNING 1
    ),
    removed_members AS (
        DELETE FROM audit.access_log_member m
         USING due d
         WHERE m.id BETWEEN d.first_id AND d.last_id
        RETURNING 1
    ),
    removed AS (
        DELETE FROM audit.access_log_entry e
         USING due d
         WHERE e.id BETWEEN d.first_id AND d.last_id
        RETURNING 1
    )
    SELECT (SELECT count(*) FROM removed) + (SELECT count(*) FROM removed_members),
           (SELECT count(*) FROM written);
    PERFORM set_config('ferroehr.access_log_folding', 'off', true);
END;
$$;

-- The search token ids among a record's ITI-81 keys: every key in the
-- integer range, which no column key reaches (audit.search_key).
CREATE FUNCTION audit.search_key_tokens(p_keys bigint[]) RETURNS integer[]
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$
    SELECT CASE WHEN p_keys IS NOT NULL THEN
           ARRAY(SELECT k::pg_catalog.int4 FROM pg_catalog.unnest(p_keys) WITH ORDINALITY AS x (k, n)
                  WHERE k OPERATOR(pg_catalog.>=) -2147483648
                    AND k OPERATOR(pg_catalog.<=) 2147483647
                  ORDER BY n) END
$$;
COMMENT ON FUNCTION audit.search_key_tokens(bigint[]) IS
    'The search token ids among the ITI-81 keys p_keys, in their order: the keys in the integer range; NULL for NULL.';

-- Merges the pending lists of the GIN search indexes of the entries and the
-- members; the frontier round calls it, so no intake statement merges them.
CREATE OR REPLACE FUNCTION audit.access_log_clean_pending() RETURNS bigint
    LANGUAGE sql VOLATILE SECURITY DEFINER
    SET search_path = audit, pg_catalog
    AS $$
    SELECT pg_catalog.gin_clean_pending_list('audit.ix_access_log_entry_search_keys'::pg_catalog.regclass)
           OPERATOR(pg_catalog.+)
           pg_catalog.gin_clean_pending_list('audit.ix_access_log_member_search_keys'::pg_catalog.regclass)
$$;

-- A token is deleted by retention only once no record names it, a member
-- included.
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
       AND NOT EXISTS (SELECT 1 FROM audit.access_log_member m
                        WHERE m.search_keys @> ARRAY[OLD.id::bigint])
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
           AND NOT EXISTS (SELECT 1 FROM audit.access_log_member m
                            WHERE m.search_keys @> ARRAY[t.id::bigint])
           AND NOT EXISTS (SELECT 1 FROM audit.audit_search_set s
                            WHERE s.tokens @> ARRAY[t.id])
        RETURNING 1
    )
    SELECT count(*) INTO v_released FROM released;
    RETURN v_released;
END;
$$;

-- The records no write holds, entries and members, as every reader of the
-- log reads them, each named by its position. A member reads as its group's
-- entry under its own uid (audit.access_log_member_uid), EHR and subject,
-- and carries no classified EHR, since its group's categories are not its
-- own; the four member columns are empty on an entry.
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
    e.id AS entry_id,
    NULL::uuid AS member_group,
    NULL::text AS member_subject,
    NULL::text AS member_namespace,
    false AS member_failed
   FROM audit.access_log_entry e
  WHERE NOT EXISTS (SELECT 1 FROM audit.access_log_hold h WHERE h.entry_id = e.id)
 UNION ALL
 SELECT m.id,
    CASE WHEN m.tombstone IS NULL THEN 'ACCESS_LOG_ENTRY' ELSE 'ACCESS_LOG_TOMBSTONE' END,
    audit.access_log_member_uid(e.uid, m.id),
    e.time_recorded,
    coalesce(m.tombstone, e.content),
    e.form,
    m.content_digest,
    m.ehr_id,
    CASE WHEN m.tombstone IS NULL THEN e.party_id END,
    CASE WHEN m.tombstone IS NULL THEN e.retain_until END,
    m.time_removed,
    m.fold_after,
    CASE WHEN m.tombstone IS NULL THEN
        (SELECT c.action_terminology FROM audit.access_log_coding c WHERE c.key = e.coding) END,
    CASE WHEN m.tombstone IS NULL THEN
        (SELECT c.action_code FROM audit.access_log_coding c WHERE c.key = e.coding) END,
    CASE WHEN m.tombstone IS NULL THEN
        (SELECT c.result_terminology FROM audit.access_log_coding c WHERE c.key = e.coding) END,
    CASE WHEN m.tombstone IS NULL THEN
        (SELECT c.result_code FROM audit.access_log_coding c WHERE c.key = e.coding) END,
    CASE WHEN m.tombstone IS NULL THEN e.shared END,
    CASE WHEN m.tombstone IS NULL THEN e.event_action END,
    CASE WHEN m.tombstone IS NULL THEN e.event_outcome END,
    CASE WHEN m.tombstone IS NULL THEN e.principal END,
    m.subject,
    CASE WHEN m.tombstone IS NULL THEN e.resource_id END,
    CASE WHEN m.tombstone IS NULL THEN e.request_id END,
    CASE WHEN m.tombstone IS NULL THEN e.client_ip END,
    NULL::text,
    audit.search_key_tokens(m.search_keys),
    CASE WHEN m.tombstone IS NULL THEN e.render_policy_id END,
    m.id,
    e.uid,
    m.subject,
    m.subject_namespace,
    m.lookup_failed
   FROM audit.access_log_member m
   JOIN audit.access_log_entry e ON e.id = m.entry_id
  WHERE NOT EXISTS (SELECT 1 FROM audit.access_log_hold h WHERE h.entry_id = m.entry_id);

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
    'access_log'::text AS chain,
    NULL::uuid AS member_group,
    NULL::text AS member_subject,
    NULL::text AS member_namespace,
    false AS member_failed
   FROM audit.access_log_entry e
   JOIN audit.audit_render_policy p ON p.id = e.render_policy_id
   LEFT JOIN audit.access_log_shared sh ON sh.digest = e.shared
 UNION ALL
 SELECT m.id, e.time_recorded, e.time_recorded, e.event_action, e.event_outcome, NULL::text,
    e.principal, m.subject, NULL::text, e.resource_id, e.client_ip, NULL::text, NULL::text,
    NULL::text, NULL::text, NULL::bigint, e.request_id, NULL::jsonb, NULL::jsonb, NULL::bigint,
    NULL::text, NULL::text, NULL::text, NULL::text, NULL::text, NULL::jsonb, NULL::text,
    NULL::text, NULL::text, NULL::text, NULL::text, false, NULL::text, NULL::jsonb,
    p.digest, NULL::jsonb, audit.search_key_tokens(m.search_keys), m.search_keys,
    e.content, sh.content, 'ACCESS_LOG_ENTRY', audit.access_log_member_uid(e.uid, m.id),
    m.ehr_id, e.form, e.shared, 'access_log'::text,
    e.uid, m.subject, m.subject_namespace, m.lookup_failed
   FROM audit.access_log_member m
   JOIN audit.access_log_entry e ON e.id = m.entry_id
   JOIN audit.audit_render_policy p ON p.id = e.render_policy_id
   LEFT JOIN audit.access_log_shared sh ON sh.digest = e.shared
  WHERE m.tombstone IS NULL;

-- The ITI-81 index of the records no write holds, entries and members, each
-- with what the search filters on and its position; a tombstone is not in
-- it. The holds' ids are read once into an array (#7166).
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
    UNION ALL
    SELECT m.id, e.time_recorded, e.event_action, e.event_outcome, e.principal,
           m.subject, e.resource_id, e.request_id, e.client_ip, NULL::text,
           audit.search_key_tokens(m.search_keys), m.search_keys, m.id
      FROM audit.access_log_member m
      JOIN audit.access_log_entry e ON e.id = m.entry_id
     WHERE m.search_keys IS NOT NULL
       AND NOT m.entry_id = ANY (ARRAY(SELECT h.entry_id FROM audit.access_log_hold h))
$$;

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
           'system'::text AS chain,
           NULL::uuid AS member_group, NULL::text AS member_subject,
           NULL::text AS member_namespace, false AS member_failed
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
           'access_log'::text,
           r.member_group, r.member_subject, r.member_namespace, r.member_failed
      FROM audit.access_log_record r
      JOIN audit.audit_render_policy p ON p.id = r.render_policy_id
      LEFT JOIN audit.access_log_shared sh ON sh.digest = r.shared;

REVOKE ALL ON FUNCTION audit.access_log_member_tombstone_only(),
                       audit.access_log_member_reject_removal() FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT SELECT, INSERT ON TABLE audit.access_log_member TO ferroehr_clinical;
        GRANT UPDATE(tombstone) ON TABLE audit.access_log_member TO ferroehr_clinical;
        GRANT SELECT ON TABLE audit.access_log_member TO ferroehr_clinical_reader;
        GRANT SELECT ON TABLE audit.access_log_position TO ferroehr_clinical;
        GRANT USAGE ON SEQUENCE audit.access_log_entry_id_seq TO ferroehr_clinical;
    END IF;
END;
$$;
