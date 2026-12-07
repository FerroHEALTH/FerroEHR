-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: the ITI-81 index reads the holds once, not once for each entry past
-- its cursor (#7166).
--
-- An ITI-81 page reads every entry past the search index's cursor and keeps
-- those no write holds. As NOT EXISTS the planner may probe pk_access_log_hold
-- once for each of them, two buffers a probe against the fifth of a buffer
-- the entry's row costs. The holds' ids are now read once into an array, an
-- init plan of the statement, and each entry is compared with it in memory.
-- entry_id is NOT NULL, so both keep the same entries. The function's
-- signature, rows and grants are unchanged.
--
-- No openEHR spec governs audit storage: our own design.

CREATE OR REPLACE FUNCTION access_log_search(p_cursor bigint)
    RETURNS TABLE (chain_seq bigint, recorded_at timestamptz, action text, outcome smallint,
                   principal text, patient_id text, resource_id text, request_id text,
                   client_ip text, ehr_id text, search_tokens integer[], search_keys bigint[],
                   entry_id bigint)
    LANGUAGE sql STABLE PARALLEL SAFE
    AS $$
    SELECT k.entry_id, k.time_recorded, e.event_action, e.event_outcome, k.principal,
           k.patient_id, e.resource_id, e.request_id, e.client_ip, e.classified_ehr_id,
           k.search_tokens, k.search_keys, k.entry_id
      FROM (SELECT i.entry_id, i.time_recorded, i.render_policy_id, i.principal, i.patient_id,
                   i.search_tokens, i.search_keys
              FROM audit.access_log_index i
            UNION ALL
            SELECT e.id, e.time_recorded, e.render_policy_id, e.principal, e.patient_id,
                   NULL::integer[], audit.search_keys(NULL::integer[], e.request_id, e.resource_id)
              FROM audit.access_log_entry e
             WHERE e.id > p_cursor
               AND e.id > (SELECT x.last_id FROM audit.access_log_index_state x WHERE x.singleton)
               AND NOT e.id = ANY (ARRAY(SELECT h.entry_id FROM audit.access_log_hold h)))
           AS k
      LEFT JOIN audit.access_log_entry e ON e.id = k.entry_id
     WHERE k.render_policy_id IS NOT NULL
$$;
