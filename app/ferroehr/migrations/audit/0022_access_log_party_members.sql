-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: a member of a grouped access record names an EHR or a party.
--
-- A request that serves several parties of the demographic model writes one
-- entry with a member per party, as one that reaches several EHRs does with
-- a member per EHR (0016). A party member keeps the party's container and
-- its class in place of an EHR; one of a PERSON also keeps that PERSON as
-- its subject, so the ITI-81 patient search finds the access by the person
-- whether or not they have an EHR (EHDS Art. 9(2)). It is rendered as its
-- group's entry as the read of that party, and names no other member.
--
-- Every member stored before names an EHR and stays as it is, its digest
-- included: a party member's digest starts with a tag of its own
-- (access_log::member::Member::digest). The views take the party in the
-- columns they have, resource_class and resource_id, so a reader of EHR
-- members reads no column more.
--
-- No openEHR spec governs audit storage: our own design.

ALTER TABLE audit.access_log_member
    ADD COLUMN party_id uuid,
    ADD COLUMN party_class text STORAGE MAIN,
    DROP CONSTRAINT ck_access_log_member_removed,
    ADD CONSTRAINT ck_access_log_member_removed
        CHECK ((tombstone IS NULL) = (time_removed IS NULL)
               AND (tombstone IS NULL) = (fold_after IS NULL)
               AND num_nonnulls(ehr_id, party_id) = CASE WHEN tombstone IS NULL THEN 1 ELSE 0 END
               AND (tombstone IS NULL
                    OR num_nonnulls(subject, subject_namespace, search_keys, result_count,
                                    category_content) = 0)),
    ADD CONSTRAINT ck_access_log_member_party_class
        CHECK ((party_id IS NULL) = (party_class IS NULL)
               AND party_class IN ('AGENT', 'GROUP', 'ORGANISATION', 'PERSON', 'ROLE',
                                   'PARTY_RELATIONSHIP', 'PARTY'));
COMMENT ON TABLE audit.access_log_member IS
    'The members of a grouped access record: one per EHR or party a request reached beside its one entry, each rendered as that entry under the member''s uid, its EHR or party, and its subject; a record of the log at its own position, sealed, held, delivered and folded as an entry is. Append-only except the replacement of a member by its tombstone.';
COMMENT ON COLUMN audit.access_log_member.ehr_id IS
    'The EHR the member records the access to; NULL on a member that names a party and on a tombstone.';
COMMENT ON COLUMN audit.access_log_member.party_id IS
    'The container of the party the member records the access to; NULL on a member that names an EHR and on a tombstone.';
COMMENT ON COLUMN audit.access_log_member.party_class IS
    'The RM class of the party, PARTY when the store does not hold it; NULL where party_id is.';
COMMENT ON COLUMN audit.access_log_member.subject IS
    'The subject of care for the ITI-81 search and the member''s access details: of the EHR as the drain found it, or the PERSON a party member names; NULL on a tombstone, when none was found and for a party of another class.';
COMMENT ON COLUMN audit.access_log_member.content_digest IS
    'The SHA-256 of the member''s facts (access_log::member::Member::digest): its group''s uid and time, its EHR or its party with the class, its subject and namespace, the lookup flag, the result count and the category content, computed by the writer; a tombstone keeps it, and its window''s seal covers it.';
COMMENT ON COLUMN audit.access_log_member.search_keys IS
    'The ITI-81 keys of the member''s rendering: audit.record_keys of the ids of its search tokens, its group''s request id, its EHR or party as the resource it read, and its group''s principal and party, written by the intake; NULL when its group is not indexed and on a tombstone.';

COMMENT ON COLUMN audit.audit_event.summary IS
    'For a summary record: the count of the refusals it stands for and the EHR ids they named. For a query that served parties the record does not name: parties_unnamed, with the count of the rows it answered.';

-- As 0016 writes it, clearing the party too.
CREATE OR REPLACE FUNCTION audit.access_log_member_tombstone_only() RETURNS trigger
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
    NEW.party_id := NULL;
    NEW.party_class := NULL;
    NEW.subject := NULL;
    NEW.subject_namespace := NULL;
    NEW.search_keys := NULL;
    NEW.result_count := NULL;
    NEW.category_content := NULL;
    NEW.time_removed := (NEW.tombstone::jsonb #>> '{time_removed,value}')::timestamptz;
    NEW.fold_after := audit.access_log_tombstone_end(NEW.tombstone);
    RETURN NEW;
END;
$$;

-- The document of a party member from p_doc, its group's document as
-- audit.access_log_member_document renders a member's: the read of the party
-- p_id of class p_class, which it names as its item and as the class of its
-- resource, without the group's domain, since a party's own is the default
-- of its resource class. A document of an EHR's member, p_class NULL, is
-- left as it is. access_log::member::Member::dressed renders the same.
CREATE FUNCTION audit.access_log_party_document(p_doc jsonb, p_class text, p_id text)
    RETURNS jsonb
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$
    SELECT CASE WHEN p_class IS NULL
                     OR p_doc OPERATOR(pg_catalog.->>) '_type' OPERATOR(pg_catalog.<>) 'ACCESS_LOG_ENTRY'
                THEN p_doc
           ELSE pg_catalog.jsonb_set(
                    pg_catalog.jsonb_set(
                        p_doc,
                        '{items}',
                        pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object(
                            '_type', 'ACCESSED_ITEM',
                            'object', pg_catalog.jsonb_build_object(
                                '_type', 'OBJECT_REF',
                                'namespace', 'local',
                                'type', p_class,
                                'id', pg_catalog.jsonb_build_object(
                                    '_type', 'HIER_OBJECT_ID', 'value', p_id)),
                            'rm_type', p_class,
                            'was_delivered',
                            p_doc OPERATOR(pg_catalog.#>) '{items,0,was_delivered}'))),
                    '{other_details,items}',
                    coalesce((SELECT pg_catalog.jsonb_agg(
                                         CASE x.v OPERATOR(pg_catalog.->>) 'archetype_node_id'
                                              WHEN 'id12'
                                              THEN pg_catalog.jsonb_set(x.v, '{value,value}',
                                                                        '"demographic"')
                                              ELSE x.v END
                                         ORDER BY x.n)
                                FROM pg_catalog.jsonb_array_elements(
                                         p_doc OPERATOR(pg_catalog.#>) '{other_details,items}')
                                     WITH ORDINALITY AS x (v, n)
                               WHERE (x.v OPERATOR(pg_catalog.->>) 'archetype_node_id')
                                     IS DISTINCT FROM 'id20'), '[]'::jsonb)) END
$$;
COMMENT ON FUNCTION audit.access_log_party_document(jsonb, text, text) IS
    'The document of the member that names the party p_id of class p_class, from the document audit.access_log_member_document gives it, as access_log::member::Member::dressed renders it; p_doc itself for a member that names an EHR.';

-- As 0016 writes it, with the class of a party member after its last column
-- and the party as the member's resource.
CREATE OR REPLACE VIEW audit.access_log_record AS
 SELECT u.id AS chain_seq,
    CASE WHEN (u.grp IS NULL AND u.time_removed IS NULL)
              OR (u.grp IS NOT NULL AND u.tombstone IS NULL)
         THEN 'ACCESS_LOG_ENTRY' ELSE 'ACCESS_LOG_TOMBSTONE' END AS record_type,
    CASE WHEN u.grp IS NULL THEN u.uid ELSE audit.access_log_member_uid(g.uid, u.id) END AS uid,
    u.time_recorded,
    CASE WHEN u.grp IS NULL THEN u.content ELSE coalesce(u.tombstone, g.content) END AS content,
    CASE WHEN u.grp IS NULL THEN u.form ELSE g.form END AS form,
    u.content_digest,
    u.ehr_id,
    CASE WHEN u.grp IS NULL THEN u.party_id WHEN u.tombstone IS NULL THEN g.party_id END AS party_id,
    CASE WHEN u.grp IS NULL THEN u.retain_until WHEN u.tombstone IS NULL THEN g.retain_until END AS retain_until,
    u.time_removed,
    u.fold_after,
    (SELECT c.action_terminology FROM audit.access_log_coding c WHERE c.key = CASE WHEN u.grp IS NULL THEN u.coding WHEN u.tombstone IS NULL THEN g.coding END)
        AS action_terminology,
    (SELECT c.action_code FROM audit.access_log_coding c WHERE c.key = CASE WHEN u.grp IS NULL THEN u.coding WHEN u.tombstone IS NULL THEN g.coding END)
        AS action_code,
    (SELECT c.result_terminology FROM audit.access_log_coding c WHERE c.key = CASE WHEN u.grp IS NULL THEN u.coding WHEN u.tombstone IS NULL THEN g.coding END)
        AS result_terminology,
    (SELECT c.result_code FROM audit.access_log_coding c WHERE c.key = CASE WHEN u.grp IS NULL THEN u.coding WHEN u.tombstone IS NULL THEN g.coding END)
        AS result_code,
    CASE WHEN u.grp IS NULL THEN u.shared WHEN u.tombstone IS NULL THEN g.shared END AS shared,
    CASE WHEN u.grp IS NULL THEN u.event_action WHEN u.tombstone IS NULL THEN g.event_action END AS event_action,
    CASE WHEN u.grp IS NULL THEN u.event_outcome WHEN u.tombstone IS NULL THEN g.event_outcome END AS event_outcome,
    CASE WHEN u.grp IS NULL THEN u.principal WHEN u.tombstone IS NULL THEN g.principal END AS principal,
    CASE WHEN u.grp IS NULL THEN u.patient_id ELSE u.subject END AS patient_id,
    CASE WHEN u.grp IS NULL THEN u.resource_id WHEN u.tombstone IS NULL THEN coalesce(u.party::text, g.resource_id) END AS resource_id,
    CASE WHEN u.grp IS NULL THEN u.request_id WHEN u.tombstone IS NULL THEN g.request_id END AS request_id,
    CASE WHEN u.grp IS NULL THEN u.client_ip WHEN u.tombstone IS NULL THEN g.client_ip END AS client_ip,
    CASE WHEN u.grp IS NULL AND u.classified THEN u.ehr_id::text END AS classified_ehr_id,
    CASE WHEN u.grp IS NULL THEN u.search_tokens
         ELSE audit.search_key_tokens(u.search_keys) END AS search_tokens,
    CASE WHEN u.grp IS NULL THEN u.render_policy_id WHEN u.tombstone IS NULL THEN g.render_policy_id END AS render_policy_id,
    u.id AS entry_id,
    g.uid AS member_group,
    u.subject AS member_subject,
    u.subject_namespace AS member_namespace,
    u.lookup_failed AS member_failed,
    coalesce(sh.content, gsh.content) AS shared_content,
    u.result_count AS member_count,
    u.category_content AS member_categories,
    u.party_class AS member_class
   FROM
    (SELECT e.id, e.id AS held_by, NULL::bigint AS grp, e.time_recorded, e.ehr_id,
            e.time_removed, e.fold_after, e.content_digest, e.uid, e.content, e.form,
            e.party_id, e.retain_until, e.coding, e.shared, e.event_action, e.event_outcome,
            e.principal, e.patient_id, e.resource_id, e.request_id, e.client_ip, e.classified,
            e.search_tokens, e.render_policy_id, NULL::text AS subject,
            NULL::text AS subject_namespace, false AS lookup_failed, NULL::text AS tombstone,
            NULL::bigint[] AS search_keys, NULL::bigint AS result_count,
            NULL::text AS category_content, NULL::uuid AS party, NULL::text AS party_class
       FROM audit.access_log_entry e
     UNION ALL
     SELECT m.id, m.entry_id, m.entry_id, m.time_recorded, m.ehr_id,
            m.time_removed, m.fold_after, m.content_digest, NULL, NULL, NULL,
            NULL, NULL, NULL, NULL, NULL, NULL,
            NULL, NULL, NULL, NULL, NULL, NULL,
            NULL, NULL, m.subject,
            m.subject_namespace, m.lookup_failed, m.tombstone,
            m.search_keys, m.result_count,
            m.category_content, m.party_id, m.party_class
       FROM audit.access_log_member m) u
   LEFT JOIN audit.access_log_entry g ON g.id = u.grp
   LEFT JOIN audit.access_log_shared sh ON sh.digest = u.shared
   LEFT JOIN audit.access_log_shared gsh ON gsh.digest = g.shared AND u.tombstone IS NULL
  WHERE NOT u.held_by = ANY (ARRAY(SELECT h.entry_id FROM audit.access_log_hold h));

-- As 0018 writes it, with a party member's class and id as its resource.
CREATE OR REPLACE VIEW audit.access_log_member_by_key AS
 SELECT m.id AS chain_seq,
    m.time_recorded AS recorded_at,
    m.time_recorded AS stored_at,
    e.event_action AS action,
    e.event_outcome AS outcome,
    NULL::text AS operation,
    e.principal,
    m.subject AS patient_id,
    m.party_class AS resource_class,
    coalesce(m.party_id::text, e.resource_id) AS resource_id,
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
    NULL::text AS ehr_id,
    NULL::text AS subject_namespace,
    false AS subject_lookup_failed,
    NULL::text AS review,
    NULL::jsonb AS category_content,
    p.digest AS render_policy,
    NULL::jsonb AS token_attributes,
    audit.search_key_tokens(m.search_keys) AS search_tokens,
    m.search_keys AS search_keys,
    e.content AS row_part,
    sh.content AS shared_part,
    'ACCESS_LOG_ENTRY' AS entry_type,
    audit.access_log_member_uid(e.uid, m.id) AS entry_uid,
    m.ehr_id AS entry_ehr,
    e.form AS stored_form,
    e.shared AS shared_digest,
    'access_log'::text AS chain,
    e.uid AS member_group,
    m.subject AS member_subject,
    m.subject_namespace AS member_namespace,
    m.lookup_failed AS member_failed,
    m.result_count AS member_count,
    m.category_content AS member_categories,
    e.render_policy_id
   FROM audit.access_log_member m
   JOIN audit.access_log_entry e ON e.id = m.entry_id
   LEFT JOIN audit.audit_render_policy p ON p.id = e.render_policy_id
   LEFT JOIN audit.access_log_shared sh ON sh.digest = e.shared
  WHERE m.tombstone IS NULL;

-- As 0016 writes it, a party member the read of its party.
CREATE OR REPLACE FUNCTION audit.access_log_member_search()
    RETURNS TABLE (chain_seq bigint, recorded_at timestamptz, action text, outcome smallint,
                   principal text, patient_id text, resource_id text, request_id text,
                   client_ip text, ehr_id text, search_tokens integer[], search_keys bigint[],
                   entry_id bigint)
    LANGUAGE sql STABLE PARALLEL SAFE
    AS $$
    SELECT m.id, m.time_recorded, e.event_action, e.event_outcome, e.principal,
           m.subject, coalesce(m.ehr_id, m.party_id)::text, e.request_id, e.client_ip, NULL::text,
           audit.search_key_tokens(m.search_keys), m.search_keys, m.id
      FROM audit.access_log_member m
      LEFT JOIN audit.access_log_entry e ON e.id = m.entry_id
     WHERE m.search_keys IS NOT NULL
       AND NOT m.entry_id = ANY (ARRAY(SELECT h.entry_id FROM audit.access_log_hold h))
$$;

-- As 0016 writes it, with a party member's class and id as its resource.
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
           NULL::text AS member_namespace, false AS member_failed,
           NULL::bigint AS member_count, NULL::text AS member_categories
      FROM audit.audit_event e
     WHERE NOT EXISTS (SELECT 1 FROM audit.audit_event_hold h WHERE h.seq = e.seq)
    UNION ALL
    SELECT e.id, e.time_recorded, e.time_recorded, e.event_action, e.event_outcome, NULL::text,
           e.principal, e.patient_id, NULL::text, e.resource_id,
           e.client_ip, NULL::text, NULL::text, NULL::text, NULL::text, NULL::bigint,
           e.request_id, NULL::jsonb, NULL::jsonb, NULL::bigint, NULL::text,
           NULL::text, NULL::text, NULL::text, NULL::text,
           NULL::jsonb, NULL::text, NULL::text, NULL::text,
           CASE WHEN e.classified THEN e.ehr_id::text END,
           NULL::text, false, NULL::text, NULL::jsonb,
           p.digest, NULL::jsonb, e.search_tokens,
           audit.record_keys(e.search_tokens, e.request_id, e.resource_id, e.principal, e.party_id),
           e.content, sh.content,
           CASE WHEN e.time_removed IS NULL THEN 'ACCESS_LOG_ENTRY' ELSE 'ACCESS_LOG_TOMBSTONE' END,
           e.uid, e.ehr_id, e.form,
           e.shared,
           'access_log'::text,
           NULL::uuid, NULL::text, NULL::text, false,
           NULL::bigint, NULL::text
      FROM audit.access_log_entry e
      JOIN audit.audit_render_policy p ON p.id = e.render_policy_id
      LEFT JOIN audit.access_log_shared sh ON sh.digest = e.shared
     WHERE NOT EXISTS (SELECT 1 FROM audit.access_log_hold h WHERE h.entry_id = e.id)
    UNION ALL
    SELECT m.id, m.time_recorded, m.time_recorded, g.event_action, g.event_outcome, NULL::text,
           g.principal, m.subject, m.party_class, coalesce(m.party_id::text, g.resource_id),
           g.client_ip, NULL::text, NULL::text, NULL::text, NULL::text, NULL::bigint,
           g.request_id, NULL::jsonb, NULL::jsonb, NULL::bigint, NULL::text,
           NULL::text, NULL::text, NULL::text, NULL::text,
           NULL::jsonb, NULL::text, NULL::text, NULL::text, NULL::text,
           NULL::text, false, NULL::text, NULL::jsonb,
           p.digest, NULL::jsonb, audit.search_key_tokens(m.search_keys),
           audit.record_keys(audit.search_key_tokens(m.search_keys), g.request_id,
                             coalesce(m.party_id::text, g.resource_id),
                             g.principal, g.party_id),
           g.content, sh.content, 'ACCESS_LOG_ENTRY'::text,
           audit.access_log_member_uid(g.uid, m.id), m.ehr_id, g.form,
           g.shared,
           'access_log'::text,
           g.uid, m.subject, m.subject_namespace, m.lookup_failed,
           m.result_count, m.category_content
      FROM audit.access_log_member m
      JOIN audit.access_log_entry g ON g.id = m.entry_id
      JOIN audit.audit_render_policy p ON p.id = g.render_policy_id
      LEFT JOIN audit.access_log_shared sh ON sh.digest = g.shared
     WHERE m.tombstone IS NULL
       AND NOT EXISTS (SELECT 1 FROM audit.access_log_hold h WHERE h.entry_id = m.entry_id);

-- As 0016 writes it, with a party member rendered as the read of its party.
-- A record whose details name no domain has the one of its resource class,
-- which is party for a demographic one.
CREATE OR REPLACE VIEW audit.access_trail AS
    SELECT e.seq AS chain_seq, e.id, e.recorded_at, e.stored_at, e.action, e.outcome,
           e.event_code, e.operation, e.principal, e.patient_id,
           e.resource_class, e.resource_id, e.client_ip, e.token_id, e.domain, e.purpose,
           e.legal_basis, e.result_count, e.request_id, e.roles, e.origins, e.origin_count,
           e.categories, e.category_basis, e.category_evidence, e.category_map_digest,
           e.acting_mode, e.assurance_level, e.assurance_value, e.professional_id,
           e.justification, e.permit, e.issuer, e.client_id, e.ehr_id,
           e.subject_namespace, e.subject_lookup_failed, e.review, e.category_content,
           e.binding, e.party, e.party_groups, e.provider, e.representation,
           e.external_fields, e.agreement, e.actor_chain, e.facilities, e.binding_detail,
           e.summary, e.token_attributes,
           NULL::text AS entry_uid, 'system'::text AS chain
      FROM audit.audit_event e
     WHERE NOT EXISTS (SELECT 1 FROM audit.audit_event_hold h WHERE h.seq = e.seq)
    UNION ALL
    SELECT t.chain_seq, NULL::uuid, t.time_recorded, t.time_recorded,
           t.event_action,
           coalesce((audit.access_detail(t.doc, 'id13') ->> 'magnitude')::smallint,
                    CASE WHEN t.doc #>> '{outcome,result,defining_code,code_string}' = 'granted'
                         THEN 0::smallint END),
           audit.access_event_code(audit.access_detail(t.doc, 'id12') ->> 'value',
                                   t.event_action),
           coalesce(audit.access_detail(t.doc, 'id39') ->> 'value',
                    t.doc #>> '{operation,defining_code,code_string}'),
           t.principal,
           audit.access_detail(t.doc, 'id22') ->> 'id',
           audit.access_detail(t.doc, 'id12') ->> 'value',
           coalesce(audit.access_detail(t.doc, 'id24') ->> 'value',
                    CASE WHEN t.doc #>> '{items,0,rm_type}' IS DISTINCT FROM 'ACCESS_LOG_RECORD'
                         THEN coalesce(t.doc #>> '{items,0,version_id,value}',
                                       CASE WHEN t.doc #>> '{items,0,object,type}'
                                                 IS DISTINCT FROM 'ACCESS_LOG'
                                            THEN t.doc #>> '{items,0,object,id,value}' END)
                    END),
           t.doc #>> '{channel,client_address}',
           coalesce(audit.access_detail(t.doc, 'id17') ->> 'value',
                    t.doc #>> '{accessor,credential,token_id}'),
           coalesce(audit.access_detail(t.doc, 'id20') ->> 'value',
                    CASE audit.access_detail(t.doc, 'id12') ->> 'value'
                         WHEN 'demographic' THEN 'party' ELSE 'clinical' END),
           coalesce(audit.access_detail(t.doc, 'id25') ->> 'value',
                    t.doc -> 'purposes' -> jsonb_array_length(coalesce(t.token -> 'purposes', '[]'::jsonb))
                        #>> '{defining_code,code_string}'),
           audit.access_detail(t.doc, 'id26') ->> 'value',
           coalesce((audit.access_detail(t.doc, 'id27') ->> 'magnitude')::bigint,
                    (t.doc #>> '{outcome,delivered}')::bigint,
                    (t.doc #>> '{query,rows}')::bigint),
           t.doc #>> '{channel,request_id}',
           CASE WHEN t.principal IS NULL AND t.roles = '[]'::jsonb THEN NULL ELSE t.roles END,
           coalesce(audit.access_details(t.doc, 'id28'),
                    nullif(jsonb_path_query_array(t.doc, '$.items[0].origins[*].system_id'),
                           '[]'::jsonb)),
           coalesce((audit.access_detail(t.doc, 'id29') ->> 'magnitude')::bigint,
                    CASE WHEN audit.access_details(t.doc, 'id28') IS NULL
                         THEN nullif(jsonb_array_length(coalesce(t.doc #> '{items,0,origins}',
                                                                 '[]'::jsonb)), 0)::bigint END),
           NULL::jsonb, NULL::text, NULL::jsonb,
           audit.access_detail(t.doc, 'id30') ->> 'value',
           audit.access_detail(t.doc, 'id32') ->> 'value',
           coalesce(audit.access_detail(t.doc, 'id33') ->> 'value',
                    t.doc #>> '{accessor,credential,assurance,defining_code,code_string}'),
           audit.access_detail(t.doc, 'id34') ->> 'value',
           audit.access_detail(t.doc, 'id35') ->> 'value',
           (SELECT jsonb_build_object('kind', a #>> '{kind,defining_code,code_string}',
                                      'reason', a ->> 'reason')
              FROM jsonb_array_elements(coalesce(t.doc -> 'authorisations', '[]'::jsonb)) a
             WHERE a ->> 'reason' IS NOT NULL LIMIT 1),
           (SELECT a #>> '{reference,id}'
              FROM jsonb_array_elements(coalesce(t.doc -> 'authorisations', '[]'::jsonb)) a
             WHERE a #>> '{kind,defining_code,code_string}' = 'permit' LIMIT 1),
           coalesce(audit.access_detail(t.doc, 'id15') ->> 'value',
                    t.doc #>> '{accessor,credential,issuer}'),
           coalesce(audit.access_detail(t.doc, 'id16') ->> 'value',
                    t.doc #>> '{accessor,credential,client_id}'),
           coalesce(audit.access_detail(t.doc, 'id21') ->> 'value',
                    t.doc #>> '{ehr_id,value}'),
           audit.access_detail(t.doc, 'id22') ->> 'issuer',
           coalesce((audit.access_detail(t.doc, 'id23') ->> 'value')::boolean, false),
           audit.access_detail(t.doc, 'id40') #>> '{defining_code,code_string}',
           (audit.access_detail(t.doc, 'id31') ->> 'value')::jsonb,
           t.binding ->> 'code',
           nullif(t.binding -> 'party', 'null'::jsonb),
           nullif(t.binding -> 'groups', '[]'::jsonb),
           nullif(t.binding -> 'provider', 'null'::jsonb),
           nullif(t.binding -> 'representation', 'null'::jsonb),
           nullif(t.binding -> 'external', '{}'::jsonb),
           nullif(t.binding -> 'agreement', 'null'::jsonb),
           nullif(t.binding -> 'actor_chain', '[]'::jsonb),
           nullif(t.binding -> 'facilities', '[]'::jsonb),
           nullif(t.binding -> 'detail', '{}'::jsonb),
           (audit.access_detail(t.doc, 'id38') ->> 'value')::jsonb,
           t.token,
           t.uid::text, 'access_log'::text
      FROM (SELECT d.*,
                   coalesce(audit.access_detail(d.doc, 'id11') ->> 'value',
                            CASE d.doc #>> '{action,defining_code,code_string}'
                                 WHEN 'C' THEN 'C' WHEN 'import' THEN 'C'
                                 WHEN 'U' THEN 'U' WHEN 'D' THEN 'D'
                                 WHEN 'R' THEN 'R' WHEN 'query' THEN 'R' WHEN 'export' THEN 'R'
                            END) AS event_action,
                   coalesce(audit.access_detail(d.doc, 'id14') ->> 'value',
                            d.doc #>> '{accessor,credential,subject}',
                            (SELECT nullif(i ->> 'id', 'UNKNOWN')
                               FROM jsonb_array_elements(
                                        coalesce(d.doc #> '{accessor,party,identifiers}', '[]'::jsonb)) i
                              WHERE i ->> 'type' = 'login' LIMIT 1)) AS principal,
                   coalesce(audit.access_details(d.doc, 'id19'),
                            (SELECT coalesce(jsonb_agg(role #> '{defining_code,code_string}'
                                                       ORDER BY n), '[]'::jsonb)
                               FROM jsonb_array_elements(
                                        coalesce(d.doc #> '{accessor,roles}', '[]'::jsonb))
                                    WITH ORDINALITY AS r(role, n)
                              WHERE n <= jsonb_array_length(coalesce(d.doc #> '{accessor,roles}', '[]'::jsonb))
                                         - jsonb_array_length(coalesce(d.token -> 'roles', '[]'::jsonb))))
                       AS roles
              FROM (SELECT r.chain_seq, r.uid, r.time_recorded, x.doc,
                           (audit.access_detail(x.doc, 'id37') ->> 'value')::jsonb AS binding,
                           (audit.access_detail(x.doc, 'id36') ->> 'value')::jsonb AS token
                      FROM audit.access_log_record r
                     CROSS JOIN LATERAL
                           (SELECT audit.access_log_document(r.content, r.shared_content,
                                                     r.record_type, r.uid, r.time_recorded,
                                                     r.ehr_id, r.request_id, r.resource_id)
                                       AS doc) AS y
                     CROSS JOIN LATERAL
                           (SELECT CASE WHEN r.member_group IS NULL THEN y.doc
                                        ELSE audit.access_log_party_document(audit.access_log_member_document(
                                                 y.doc, r.member_subject, r.member_namespace,
                                                 r.member_failed, r.member_count,
                                                 r.member_categories),
                                                 r.member_class, r.resource_id) END AS doc) AS x
                     WHERE r.record_type = 'ACCESS_LOG_ENTRY') AS d) AS t;
