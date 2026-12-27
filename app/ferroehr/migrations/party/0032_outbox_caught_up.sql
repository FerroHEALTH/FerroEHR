-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: when each feed reader last caught up outside the feed (#8432).
--
-- A reader that starts, or that lost rows to the retention prune, reads the
-- record itself and then acknowledges. That read shows nothing of an EHR under
-- a legal mark, and the feed holds no event of it any more. So the outbox
-- remembers when the reader acknowledged past what it could not read, and from
-- which seq on the feed serves it: when a mark is lifted that stood at that
-- moment, the commits of the EHR are written again for the reader.
--
-- A reader registered before this file counts as caught up now, so the EHRs
-- marked today are written again for it once. It knows the commits it has by
-- their contribution_id.
--
-- No legal mark withholds a demographic commit, so nothing reads the two
-- columns here: the registry is one code path over two schemas.
--
-- No openEHR spec governs eventing: our own design.
--
-- Runs with search_path = party, ext, public.

ALTER TABLE event_outbox_reader
    ADD COLUMN caught_up_at timestamptz,
    ADD COLUMN caught_up_seq bigint NOT NULL DEFAULT 0;
UPDATE event_outbox_reader SET caught_up_at = now(), caught_up_seq = last_seq;

COMMENT ON COLUMN event_outbox_reader.caught_up_at IS 'When the reader last acknowledged past commits the feed did not serve it: its first acknowledgement, or one after it lost rows to the prune. NULL before the first.';
COMMENT ON COLUMN event_outbox_reader.caught_up_seq IS 'The event_outbox.seq that acknowledgement named: the feed serves the reader every later row.';
