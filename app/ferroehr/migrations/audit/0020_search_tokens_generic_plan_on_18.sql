-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: search_tokens_of keeps its plans on PostgreSQL 18 (#8080).
--
-- On 18 the function runs statements of its own over the arrays it is given
-- (0012). The planner knows the length of the arrays of one call and assumes
-- a length for the general plan, so the plan made for the call can look
-- cheaper every time and the statement is planned on every audit write. The
-- setting takes the general plan, which reads the tokens and sets by their
-- unique indexes, as audit.audit_intake_release does (0006). On 19 the file
-- changes nothing.
--
-- No openEHR spec governs audit storage: our own design.

DO $$
BEGIN
    IF pg_catalog.current_setting('server_version_num')::integer >= 190000 THEN
        RETURN;
    END IF;
    ALTER FUNCTION audit.search_tokens_of(integer[], text[], text[], text[], boolean[], integer)
        SET plan_cache_mode = force_generic_plan;
END;
$$;
