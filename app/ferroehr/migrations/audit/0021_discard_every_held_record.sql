-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: a discard removes every record a reservation holds (#8418).
--
-- A held record is deleted only while its hold stands, which the deletion
-- triggers read for each row. A BEFORE ROW trigger sees the rows the same
-- statement has already deleted (PostgreSQL 18, "Visibility of Data Changes",
-- https://www.postgresql.org/docs/18/trigger-datachanges.html), so the holds
-- go in a statement of their own once all of their records are gone.
--
-- No openEHR spec governs audit storage: our own design.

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
    DELETE FROM audit.access_log_member m
     USING audit.access_log_hold h
     WHERE h.entry_id = m.entry_id AND h.reserved_by = ANY (p_ids);
    GET DIAGNOSTICS v_members = ROW_COUNT;
    DELETE FROM audit.access_log_entry e
     USING audit.access_log_hold h
     WHERE h.entry_id = e.id AND h.reserved_by = ANY (p_ids);
    GET DIAGNOSTICS v_entries = ROW_COUNT;
    DELETE FROM audit.access_log_hold WHERE reserved_by = ANY (p_ids);
    DELETE FROM audit.audit_event e
     USING audit.audit_event_hold h
     WHERE h.seq = e.seq AND h.reserved_by = ANY (p_ids);
    GET DIAGNOSTICS v_others = ROW_COUNT;
    DELETE FROM audit.audit_event_hold WHERE reserved_by = ANY (p_ids);
    PERFORM set_config('ferroehr.audit_discarding', 'off', true);
    RETURN v_members + v_entries + v_others;
END;
$$;
