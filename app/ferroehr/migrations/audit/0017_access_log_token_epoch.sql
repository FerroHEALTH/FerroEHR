-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: the access log's intake checks the search token ids its writer
-- learned against the token epoch, as the system intake has since #7710,
-- and the generation row it read FOR SHARE is gone (#7721).
--
-- The intake read audit.audit_search_token_generation FOR SHARE in every
-- statement that carried a token: each read locked the one row, wrote WAL
-- and, with two writers in flight, made a MultiXact. The epoch is a
-- sequence, which no snapshot hides, and every statement that deletes a
-- search token now takes the exclusive hold on the tokens before it moves
-- the epoch, holding both until it commits. An intake reads the epoch only
-- after its shared hold is granted, so it reads the epoch of every deletion
-- that committed before it and no deletion runs until it commits.
--
-- No openEHR spec governs audit storage: our own design.

CREATE OR REPLACE FUNCTION audit.audit_search_token_epoch_move() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    PERFORM audit.lock_search_tokens();
    PERFORM pg_catalog.nextval('audit.audit_search_token_epoch'::regclass);
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION audit.audit_search_token_epoch_move() IS
    'Takes the exclusive hold on the search tokens until the transaction ends, then moves the token epoch: the statement trigger of every deletion of a search token (#7710, #7721).';

CREATE OR REPLACE FUNCTION audit.release_search_tokens(p_tokens integer[]) RETURNS bigint
    LANGUAGE plpgsql VOLATILE
    SET search_path = audit, pg_catalog
    AS $$
DECLARE
    v_released bigint;
BEGIN
    IF cardinality(coalesce(p_tokens, '{}')) = 0 THEN
        RETURN 0;
    END IF;
    -- The deletion's statement trigger takes the exclusive hold and moves
    -- the epoch first (audit.audit_search_token_epoch_move), so an intake
    -- statement naming token ids it holds in memory is refused.
    WITH released AS (
        DELETE FROM audit.audit_search_token t
         WHERE t.id = ANY (p_tokens)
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

DROP TABLE audit.audit_search_token_generation;

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT SELECT ON SEQUENCE audit.audit_search_token_epoch TO ferroehr_clinical;
    END IF;
END;
$$;
