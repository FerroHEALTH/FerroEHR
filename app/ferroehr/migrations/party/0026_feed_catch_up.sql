-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: whether the PMIR feed is whole, and the reading back that makes it so
-- (#8342).
--
-- A Registry that can deliver no longer sets the subscription to `error`, and
-- neither PMIR transaction numbers a message, so what was missed cannot be told
-- from the messages. The state at the Registry can: unless the Registry states
-- that it goes on where it stopped, once the feed is active again each tied patient is read back one by one, and a difference is stored
-- as a message of its own and applied as every other one.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.94.4.1.3).
--
-- Runs with search_path = party, ext, public.

CREATE TABLE pmir_feed (
    -- Always true: the table holds one row.
    singleton      boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    -- Since when the feed may miss changes: the last check that found it whole.
    -- NULL while nothing is known to be missing.
    stopped_since  timestamptz,
    -- Whether the Registry states that it goes on where it stopped.
    resumes        boolean NOT NULL DEFAULT false,
    -- Whether something may be missing that the feed will not send any more, so
    -- the tied patients are read back once it is active.
    read_due       boolean NOT NULL DEFAULT false,
    -- When the reading back began; NULL when none is under way.
    reading_since  timestamptz,
    -- The Registry's Patient.id read last, in id order.
    read_through   text,
    patients_read  bigint NOT NULL DEFAULT 0,
    patients_total bigint NOT NULL DEFAULT 0,
    -- The Patient.ids the Registry gave no answer for in this reading.
    unanswered     text[] NOT NULL DEFAULT '{}',
    -- The last period the feed may have missed changes in, and when the reading
    -- back had made up for it.
    behind_from    timestamptz,
    behind_until   timestamptz
);
COMMENT ON TABLE pmir_feed IS 'Whether the PMIR feed is whole, and how far the reading back of the tied patients is; no specification governs it, our own design.';

-- Where a message came from: the feed, or a difference found by reading back.
ALTER TABLE pmir_message
    ADD COLUMN origin text NOT NULL DEFAULT 'feed',
    ADD CONSTRAINT ck_pmir_message_origin CHECK (origin IN ('feed', 'read-back'));
COMMENT ON COLUMN pmir_message.origin IS 'feed for an ITI-93 message, read-back for a state read from the Registry (ITI-78) that differed from the store.';
