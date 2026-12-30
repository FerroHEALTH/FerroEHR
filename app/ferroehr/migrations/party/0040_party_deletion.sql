-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a party and a relationship that were physically deleted are remembered
-- by id, as clinical.ehr_deletion remembers an EHR, so a load of an older dump
-- leaves them out (#8695, GDPR Art. 17). No openEHR spec governs a dump or a
-- physical deletion: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE TABLE party_deletion (
    vo_id      uuid        NOT NULL,
    deleted_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT pk_party_deletion PRIMARY KEY (vo_id)
);
COMMENT ON TABLE party_deletion IS 'One row per physically deleted party or relationship: its id and when it was deleted, nothing of its content. Read by a load, which leaves such an object out. Our own design (#8695).';

-- Written by the trigger that notes an erasure for the journal of withdrawals.
CREATE OR REPLACE FUNCTION withdrawal_noted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    INSERT INTO party_deletion (vo_id) SELECT vo_id FROM gone
    ON CONFLICT (vo_id) DO UPDATE SET deleted_at = EXCLUDED.deleted_at;
    INSERT INTO withdrawal_note (object_id) SELECT vo_id FROM gone
     WHERE (SELECT h.kept FROM withdrawal_head h);
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION withdrawal_noted() IS 'Notes in party_deletion, and for the journal in withdrawal_note, the parties a statement erased. Our own design (#8361, #8695).';

DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT SELECT, INSERT, UPDATE ON TABLE party_deletion TO ferroehr_party;
    END IF;
END
$$;

-- What an earlier release erased, as far as the store still says it: the journal
-- of withdrawals and the notices of the change feed name it.
INSERT INTO party_deletion (vo_id, deleted_at)
SELECT p.id, min(p.at)
  FROM (SELECT object_id, now() FROM withdrawal
        UNION ALL SELECT object_id, now() FROM withdrawal_note
        UNION ALL SELECT (v.member ->> 'vo_id')::uuid, o.committed_at
          FROM event_outbox o, LATERAL jsonb_array_elements(
               CASE WHEN o.envelope ->> 'event' = 'erase' THEN o.envelope -> 'versions' END) v (member)) p (id, at)
 WHERE p.id NOT IN ('00000000-0000-0000-0000-000000000000', 'ffffffff-ffff-ffff-ffff-ffffffffffff')
   AND NOT EXISTS (SELECT FROM vo_head h WHERE h.vo_id = p.id)
 GROUP BY p.id;
