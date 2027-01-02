-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: who confirmed a merge, and since when somebody waits for it (#8869).
--
-- A PERSON that holds a record joined by a merge nobody confirmed is given no sign-in and no
-- representation. An administrator confirms one merge, or every one up to a moment.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

ALTER TABLE pmir_merge
    -- Who confirmed it, when, and the reason given for one that was not waiting.
    ADD COLUMN confirmed_by   text,
    ADD COLUMN confirmed_at   timestamptz,
    ADD COLUMN confirm_reason text,
    -- When a sign-in or a representation was last refused because of it.
    ADD COLUMN refused_at     timestamptz,
    -- What the digest of it is keyed with, never printed.
    ADD COLUMN seal           uuid NOT NULL DEFAULT gen_random_uuid(),
    ADD CONSTRAINT ck_pmir_merge_confirmed
        CHECK ((confirmed_by IS NULL) = (confirmed_at IS NULL));
COMMENT ON COLUMN pmir_merge.confirmed_by IS 'The administrator who confirmed the merge; NULL while nobody did, and again once it moved a record subject nobody approved. Our own design (#8869).';
COMMENT ON COLUMN pmir_merge.refused_at IS 'When a sign-in or a representation was last refused because nobody confirmed the merge. Our own design (#8869).';

-- A merge an administrator approved is confirmed; the message names both its patients.
UPDATE pmir_merge m
   SET confirmed_by = g.decided_by, confirmed_at = g.received_at
  FROM pmir_message g
 WHERE g.message_id = m.message_id AND g.approves IS NOT NULL AND g.decided_by IS NOT NULL
   AND g.identities @> ARRAY[m.merged_pix, m.survivor_pix];
