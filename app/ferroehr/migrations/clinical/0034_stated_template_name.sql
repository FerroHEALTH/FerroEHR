-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: a stored composition names the template it states, held here or not.
--
-- version.template_id is what the access decision, the queries and the update of a
-- composition read, and it references template_ref. A composition copied from
-- another system may state a template this server does not hold, so template_ref
-- also keeps such a name, marked as stated and not as provisioned: the reference
-- holds, and nothing takes the name for a template of this server.
--
-- version_without_template lists each object with a version that has content and
-- names no template. A row trigger lists it in the transaction that writes the
-- version, so what a replica of an earlier release writes beside this one is
-- listed too. Every start fills the listed objects from their root nodes and
-- takes them off the list. The next file lists the objects stored before.
--
-- A trigger and not a statement of the server, since only the database sees what
-- both releases write. Its condition is read on the new row alone, so a version
-- that names its template costs a comparison and no call.
--
-- Nothing here reads a stored version. The two statements that lock a table come
-- last: the trigger waits for the open commits and holds new ones for a moment,
-- then the column does the same to the template registry. In that order neither
-- waits for a commit that waits for it.
--
-- No openEHR spec governs an upgrade or these tables: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE version_without_template (
    vo_id uuid NOT NULL,
    CONSTRAINT pk_version_without_template PRIMARY KEY (vo_id)
);
COMMENT ON TABLE version_without_template IS 'The objects with a COMPOSITION version whose content may state a template version.template_id does not name; each start fills them and takes them off the list. Our own design.';

CREATE FUNCTION version_template_unnamed() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    INSERT INTO version_without_template (vo_id) VALUES (NEW.vo_id) ON CONFLICT DO NOTHING;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION version_template_unnamed() IS
    'Lists the object of a COMPOSITION version stored without the name of its template (version_without_template).';
REVOKE ALL ON FUNCTION version_template_unnamed() FROM PUBLIC;

CREATE TRIGGER version_template_unnamed
    AFTER INSERT ON version
    FOR EACH ROW
    WHEN (NEW.kind = 'COMPOSITION' AND NEW.template_id IS NULL AND NEW.body IS NOT NULL)
    EXECUTE FUNCTION version_template_unnamed();

ALTER TABLE template_ref
    ADD COLUMN provisioned boolean NOT NULL DEFAULT true;
COMMENT ON COLUMN template_ref.provisioned IS 'Whether a definition of this server provides the template; false for a name only a copied composition states. Our own design.';
COMMENT ON TABLE template_ref IS 'Registry of the template addresses a stored version names: every provisioned one (union of template_store.template_id and template-kind adl2_artefact.hrid), and those a copied composition states that this server does not hold. FK target of version.template_id: the dialect-complete delete/commit race guard (an extension — no openEHR spec governs storage integrity).';
