-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: the record of an administrative operation names the EHR it changed
-- (#8365), in the column a classified access names its own in. Comment alone:
-- no row and no type changes, and a record written before names none.
--
-- No specification governs it: our own design.
--
-- Runs with search_path = audit, public.

COMMENT ON COLUMN audit.audit_event.ehr_id IS
    'The EHR the record''s document names: the one a classified access reached, or the one an administrative operation changed, such as a restriction of processing; NULL on every other record. A linkage record never has one, so it pairs no party with its EHR.';
