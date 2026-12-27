-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: a part of a text finds the parties that hold it.
--
-- An AQL `LIKE '*part*'` on a text of an ELEMENT value had no index, so a rare
-- name read every person. The AQL engine now adds the condition that some
-- ELEMENT of the same version holds every three characters in a row the
-- pattern names (crate::aql::sql::grams, ext.text_grams), and enters here. The
-- index holds the text of every ELEMENT value of every party, whatever its
-- archetype, and is partial on the texts that have a run: a date has none and
-- writes nothing here.
--
-- A commit appends its rows to the pending list, which every search reads
-- whole, so the list is kept to 512 kB (PostgreSQL 18, "GIN Fast Update
-- Technique").
--
-- The planner takes no statistics of an expression from a partial index, so
-- the statistics object gives it how often each run occurs: a rare part enters
-- here, a common one is met while the page is read in its order.
--
-- The build holds writes to the parties back and lets reads go on.
--
-- No openEHR spec governs access paths: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE INDEX idx_node_hot_value_grams
    ON node_hot USING gin (ext.text_grams(ext.node_search_text(value_type, value_text, data)))
    WITH (fastupdate = on, gin_pending_list_limit = 512)
    WHERE rm_type = 'ELEMENT' AND ext.text_grams(ext.node_search_text(value_type, value_text, data)) IS NOT NULL;

CREATE STATISTICS st_node_hot_value_grams
    ON (ext.text_grams(ext.node_search_text(value_type, value_text, data))) FROM node_hot;
