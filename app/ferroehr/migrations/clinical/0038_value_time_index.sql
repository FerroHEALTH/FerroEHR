-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the times of the day are found without reading every value (#8510).
--
-- An AQL equality on the `value` member of an ELEMENT value with a text that
-- can be a time ('10:45', and also '104500', '2026' or any number of six digits
-- that reads as one) equals every stored DV_TIME of that instant. A time may
-- carry any offset, so its text may start with any hour and no range of the
-- texts in idx_node_hot_value_search holds them. The AQL engine
-- (crate::aql::sql::instants) reads the texts there and the times here, and
-- holds each to the instant.
--
-- The index holds the DV_TIME values alone, by the node id the path names: a
-- commit writes one entry for each it holds and none for any other value. The
-- value lies in the typed columns or in the fragment (crate::storage::slim), so
-- the predicate reads its type from whichever holds it. The planner takes no
-- statistics of an expression from a partial index, so the statistics object
-- gives it how few of the values are times.
--
-- The build reads the node table once. It holds commits back and lets reads go
-- on.
--
-- No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE INDEX idx_node_hot_value_time
    ON node_hot (archetype)
    WHERE rm_type = 'ELEMENT'
      AND COALESCE(value_type, data -> 'value' ->> '_type') = 'DV_TIME';
CREATE STATISTICS st_node_hot_value_time
    ON (COALESCE(value_type, data -> 'value' ->> '_type')) FROM node_hot;

-- The index on the commit time of an outbox row goes, so a commit that writes
-- one writes as many index entries as before. The retention prune, its reader,
-- takes the oldest rows by the primary key: a row's seq follows its time but
-- for commits of the same moment. Dropping an index locks the table until the
-- file ends, so it comes last.
DROP INDEX idx_event_outbox_committed;
