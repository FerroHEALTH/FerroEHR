-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: request_revisions reads each revision in its own subquery (#7740).
--
-- A statement that selects an EHR's settings revision reads the policy and
-- the definition revision beside it in two scalar subqueries over this view
-- (`access_revision!`). Over the join of 0009 each subquery read both
-- singleton tables, so the statement read each of them twice. Each column is
-- now a subquery of its own table, and the planner drops the column a
-- statement does not select, so the statement reads each table once. The
-- view keeps its columns and its one row, so every statement that selects
-- both reads both once, as before, and keeps its privileges (PostgreSQL 18,
-- CREATE VIEW, "CREATE OR REPLACE VIEW").
--
-- No openEHR spec governs the copies: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE OR REPLACE VIEW request_revisions WITH (security_invoker = true) AS
SELECT (SELECT p.revision FROM clinical.policy_revision p WHERE p.singleton) AS policy,
       (SELECT d.revision FROM clinical.definition_revision d WHERE d.singleton) AS definitions;
COMMENT ON VIEW request_revisions IS 'The policy_revision and the definition_revision, one row, each column a subquery of its own table, so a statement reads only the table of each column it selects; read in scalar subqueries beside access_revision_of by the statement that selects it. Our own design.';
