-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: an ITI-81 page reads each render policy and each shared part once
-- (#7722).
--
-- The page reads each record it serves by its key through
-- audit.access_log_by_key or audit.access_log_member_by_key, and each view
-- joined the record's render policy and its shared part, so a page of 20
-- records read the one policy row 20 times and each shared part once for
-- every record naming it. Both views now name the record's render policy id
-- and join the policy and the shared part as LEFT JOINs on their unique
-- keys, which the planner leaves out of a statement that reads neither
-- column. The page reads the policy's digest and the shared part once each,
-- on the first record naming them, and gives the digest to every record of
-- that policy. The policy table is append-only, so every record keeps its
-- policy; a record naming a policy the store does not hold is no longer
-- left out of the page by the inner join, and its read fails instead.
--
-- No openEHR spec governs audit storage: our own design.

-- One indexed entry of the log as audit_record holds it, read by its key
-- (#6320), with its render policy id (#7722).
CREATE OR REPLACE VIEW audit.access_log_by_key AS
 SELECT e.id AS chain_seq,
    e.time_recorded AS recorded_at,
    e.time_recorded AS stored_at,
    e.event_action AS action,
    e.event_outcome AS outcome,
    NULL::text AS operation,
    e.principal,
    e.patient_id AS patient_id,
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
    e.search_tokens AS search_tokens,
    audit.record_keys(e.search_tokens, e.request_id, e.resource_id, e.principal, e.party_id) AS search_keys,
    e.content AS row_part,
    sh.content AS shared_part,
    CASE WHEN e.time_removed IS NULL THEN 'ACCESS_LOG_ENTRY' ELSE 'ACCESS_LOG_TOMBSTONE' END AS entry_type,
    e.uid AS entry_uid,
    e.ehr_id AS entry_ehr,
    e.form AS stored_form,
    e.shared AS shared_digest,
    'access_log'::text AS chain,
    NULL::uuid AS member_group,
    NULL::text AS member_subject,
    NULL::text AS member_namespace,
    false AS member_failed,
    NULL::bigint AS member_count,
    NULL::text AS member_categories,
    e.render_policy_id
   FROM audit.access_log_entry e
   LEFT JOIN audit.audit_render_policy p ON p.id = e.render_policy_id
   LEFT JOIN audit.access_log_shared sh ON sh.digest = e.shared;

-- One live member of the log as audit_record holds it, read by its key, with
-- its group's render policy id (#7667, #7722).
CREATE OR REPLACE VIEW audit.access_log_member_by_key AS
 SELECT m.id AS chain_seq,
    m.time_recorded AS recorded_at,
    m.time_recorded AS stored_at,
    e.event_action AS action,
    e.event_outcome AS outcome,
    NULL::text AS operation,
    e.principal,
    m.subject AS patient_id,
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
