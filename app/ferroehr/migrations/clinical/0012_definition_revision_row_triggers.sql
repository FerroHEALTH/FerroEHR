-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: definition_revision moves only when a definition row changes (#6933).
--
-- The statement triggers of 0002 fired on a statement that changed no row
-- too (PostgreSQL 18 CREATE TRIGGER: "an operation that modifies zero rows
-- will still result in the execution of any applicable FOR EACH STATEMENT
-- triggers"), so an upload refused by INSERT ... ON CONFLICT DO NOTHING
-- updated the revision row and held its lock until the refusal rolled back.
-- Row triggers fire only for a row the statement changed; TRUNCATE has
-- statement triggers alone, so it keeps one. definition_changed() still
-- moves the revision once per transaction through its transaction marker.
--
-- No openEHR spec governs the caches: our own design.
--
-- Runs with search_path = clinical, ext, public.

DROP TRIGGER template_store_definition_changed ON template_store;
DROP TRIGGER adl2_artefact_definition_changed ON adl2_artefact;

CREATE TRIGGER template_store_definition_changed
    AFTER INSERT OR UPDATE OR DELETE ON template_store
    FOR EACH ROW EXECUTE FUNCTION definition_changed();
CREATE TRIGGER template_store_definition_truncated
    AFTER TRUNCATE ON template_store
    FOR EACH STATEMENT EXECUTE FUNCTION definition_changed();
CREATE TRIGGER adl2_artefact_definition_changed
    AFTER INSERT OR UPDATE OR DELETE ON adl2_artefact
    FOR EACH ROW EXECUTE FUNCTION definition_changed();
CREATE TRIGGER adl2_artefact_definition_truncated
    AFTER TRUNCATE ON adl2_artefact
    FOR EACH STATEMENT EXECUTE FUNCTION definition_changed();

COMMENT ON FUNCTION definition_changed() IS
    'Moves definition_revision.revision once in a transaction that changes a row of template_store or adl2_artefact (or truncates one), so every replica drops the definition copies it built before the change at its next request.';
