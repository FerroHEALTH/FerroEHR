-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the outbox remembers the highest seq its prune removed (#7368).
--
-- A reader that restores its own position from a backup reads the feed again
-- from below its cursor. The read is whole only while the prune has removed no
-- row after that position, and a seq can be missing for other reasons (a
-- commit that rolled back drew one), so the prune records the highest seq it
-- removed and a read from a lower position answers 410.
--
-- No openEHR spec governs eventing: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE event_outbox_horizon (
    one            boolean NOT NULL DEFAULT true,
    pruned_through bigint  NOT NULL DEFAULT 0,
    CONSTRAINT pk_event_outbox_horizon PRIMARY KEY (one),
    CONSTRAINT ck_event_outbox_horizon_one CHECK (one),
    CONSTRAINT ck_event_outbox_horizon_seq CHECK (pruned_through >= 0)
);
INSERT INTO event_outbox_horizon DEFAULT VALUES;

COMMENT ON TABLE event_outbox_horizon IS 'The one row of what the retention prune has removed from event_outbox: a feed read from a position below pruned_through may miss rows and answers 410. Our own design (#7368).';
COMMENT ON COLUMN event_outbox_horizon.pruned_through IS 'The highest event_outbox.seq the prune has removed; 0 while it has removed none.';
