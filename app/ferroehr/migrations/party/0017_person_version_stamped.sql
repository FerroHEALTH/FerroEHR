-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a PERSON version stamps its party in place of a notification
-- (#7003).
--
-- Each commit that wrote a PERSON version notified ferroehr_party_binding
-- with its container, so every replica dropped the name it held. PostgreSQL
-- delivers the notifications of different transactions in the order the
-- transactions committed (PostgreSQL 19, NOTIFY), so PERSON commits about
-- different people waited on each other. A replica holds the names of bound
-- PERSONs only, which its lookup copy confirms by the binding stamps, so a
-- version of a PERSON that holds a live binding key stamps {"p": party} in
-- binding_stamp with its transaction id, and a request reads the change with
-- the stamps the lookup copy's snapshot did not see. A PERSON that becomes
-- bound in the same transaction is stamped by binding_changed with its key
-- row. Nothing notifies ferroehr_party_binding any more.
--
-- No openEHR spec governs the copies or their stamps: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE OR REPLACE FUNCTION person_version_changed() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
DECLARE
    subject uuid := CASE WHEN TG_OP = 'DELETE' THEN OLD.vo_id ELSE NEW.vo_id END;
BEGIN
    INSERT INTO binding_stamp AS t (change, stamped_xid)
    SELECT jsonb_build_object('p', subject), pg_current_xact_id()
     WHERE EXISTS (SELECT FROM binding_identifier b
                    WHERE b.party_id = subject AND b.selector = 'key' AND b.retired_at IS NULL)
    ON CONFLICT (change) DO UPDATE SET stamped_xid = EXCLUDED.stamped_xid
     WHERE t.stamped_xid IS DISTINCT FROM EXCLUDED.stamped_xid;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION person_version_changed() IS
    'Stamps the container of a bound PERSON whose version was written, changed or removed in binding_stamp, so every replica drops its name at its next confirming read (#7003).';
