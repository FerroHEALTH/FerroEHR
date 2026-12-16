-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: the system intake checks a record's render policy itself, and the
-- foreign key that checked it is gone; a system write may name the search
-- tokens it learned by their ids (#7710).
--
-- The foreign key fk_audit_event_render_policy took a FOR KEY SHARE lock on
-- the policy row for every record written, and each lock wrote WAL. The
-- policy table is append-only (its triggers refuse UPDATE, DELETE and
-- TRUNCATE), so a policy that exists when a record is written exists for as
-- long as the record does, and the intake statement's existence check holds
-- what the foreign key held, as the access log's intake has since #5887. The
-- intake names the policy by its id and writes its digest into the record.
-- The verifier still reports a record whose policy is missing.
--
-- A system write that runs on its own names the search_tokens value its
-- writer learned the same tokens resolved to, in place of the tokens' text,
-- with the token epoch it learned them under. Every statement that deletes
-- search tokens moves the epoch first, and retention deletes a token only
-- under the exclusive hold on the tokens. The intake takes the shared hold
-- and then reads the epoch from the sequence, which no snapshot hides, so a
-- write whose epoch is behind is refused and sent again with the text, and a
-- write whose epoch is current names tokens that stay until it commits. The
-- sequence is read without a row lock, so the check writes no WAL. A shared
-- set is never deleted.
--
-- No openEHR spec governs audit storage: our own design.

ALTER TABLE audit.audit_event DROP CONSTRAINT fk_audit_event_render_policy;

CREATE FUNCTION audit.audit_event_intake_unknown_policy(p_id integer)
    RETURNS bytea
    LANGUAGE plpgsql VOLATILE
    SET search_path = pg_catalog
    AS $$
BEGIN
    RAISE EXCEPTION 'a system record names the render policy %, which the store does not hold', p_id
        USING ERRCODE = 'foreign_key_violation';
END;
$$;
COMMENT ON FUNCTION audit.audit_event_intake_unknown_policy(integer) IS
    'Raises foreign_key_violation for a system record naming a render policy the store does not hold (#7710).';

CREATE SEQUENCE audit.audit_search_token_epoch AS bigint;
COMMENT ON SEQUENCE audit.audit_search_token_epoch IS
    'The epoch of the search token ids a system writer holds in memory: moved by every statement that deletes a search token (#7710).';

CREATE FUNCTION audit.audit_search_token_epoch_move() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = audit, pg_catalog
    AS $$
BEGIN
    PERFORM pg_catalog.nextval('audit.audit_search_token_epoch'::regclass);
    RETURN NULL;
END;
$$;
CREATE TRIGGER audit_search_token_epoch_move
    BEFORE DELETE ON audit.audit_search_token
    FOR EACH STATEMENT EXECUTE FUNCTION audit.audit_search_token_epoch_move();

CREATE FUNCTION audit.audit_event_intake_stale_tokens(p_epoch bigint)
    RETURNS integer[]
    LANGUAGE plpgsql VOLATILE
    SET search_path = pg_catalog
    AS $$
BEGIN
    RAISE EXCEPTION 'a system record names search token ids of epoch %, which retention has moved past', p_epoch
        USING ERRCODE = 'foreign_key_violation';
END;
$$;
COMMENT ON FUNCTION audit.audit_event_intake_stale_tokens(bigint) IS
    'Raises foreign_key_violation for a system record naming search token ids learned under an epoch retention has moved past (#7710).';

REVOKE ALL ON FUNCTION audit.audit_event_intake_unknown_policy(integer),
                       audit.audit_event_intake_stale_tokens(bigint),
                       audit.audit_search_token_epoch_move() FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT EXECUTE ON FUNCTION audit.audit_event_intake_unknown_policy(integer),
                                  audit.audit_event_intake_stale_tokens(bigint)
            TO ferroehr_clinical;
        GRANT SELECT ON SEQUENCE audit.audit_search_token_epoch TO ferroehr_clinical;
    END IF;
END;
$$;
