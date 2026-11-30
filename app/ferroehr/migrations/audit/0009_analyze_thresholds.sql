-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- audit: what autovacuum's ANALYZE reads of the append-only record tables
-- (#6932).
--
-- These tables only grow, so at the default analyze scale factor of 10 % a
-- young table is analyzed again every time it grows by a tenth, about once a
-- minute under load, and each run samples the whole table. A fixed threshold
-- of 20,000 changed rows before the scale factor applies spaces those runs
-- while a table is young; a large table keeps the default. The planner keeps
-- estimating the monotone keys past the histogram's end by probing their
-- btree indexes, so the time and id ranges a reader asks for stay estimated
-- between runs.
--
-- No statement filters, joins or sorts on access_log_entry.content as a bare
-- column: every filter reads it through an expression (content::jsonb #>>,
-- @>, strpos), which takes no column statistics. Its statistics, the widest
-- column sampled, are left out.
--
-- Nothing here changes how or when a record is written, held or sealed. No
-- openEHR spec governs storage tuning: our own design (PostgreSQL, "Routine
-- Vacuuming", The Autovacuum Daemon; ALTER TABLE, SET STATISTICS).

ALTER TABLE audit.access_log_entry ALTER COLUMN content SET STATISTICS 0;
ALTER TABLE audit.access_log_entry SET (autovacuum_analyze_threshold = 20000);
ALTER TABLE audit.access_log_index SET (autovacuum_analyze_threshold = 20000);
ALTER TABLE audit.audit_event SET (autovacuum_analyze_threshold = 20000);
