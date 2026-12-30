-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: how often each type of value occurs (#8510).
--
-- idx_node_hot_value_time, which the next file builds, holds the DV_TIME values
-- alone. The planner takes no statistics of an expression from a partial index,
-- so this object gives it how few of the values are times.
--
-- No openEHR spec governs statistics: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE STATISTICS st_node_hot_value_time
    ON (COALESCE(value_type, data -> 'value' ->> '_type')) FROM node_hot;
