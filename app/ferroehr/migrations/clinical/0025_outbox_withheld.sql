-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the outbox remembers which events a reader was not served (#8334).
--
-- A read leaves out the events of an EHR under a legal mark (GDPR Art. 18,
-- Art. 21(6), docs/law/eu/gdpr/text.html) and those the access evaluator
-- denies the reader. The reader then acknowledges past them, so when the mark
-- is lifted or the denial ends it would never learn of those versions. A read
-- therefore records what it left out for that reader, and once the reader may
-- read it the event is written again as a new outbox row for that reader
-- alone. The feed says nothing while the mark or the denial stands.
--
-- The row carries its own copy of the envelope, because the retention prune
-- removes the outbox row once every reader has acknowledged it. The foreign
-- key removes it when its contribution is erased.
--
-- No openEHR spec governs eventing: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE event_outbox_withheld (
    reader          text   NOT NULL,
    seq             bigint NOT NULL,
    contribution_id uuid   NOT NULL,
    ehr_id          uuid   NOT NULL,
    envelope        jsonb  NOT NULL,
    CONSTRAINT pk_event_outbox_withheld PRIMARY KEY (reader, seq),
    CONSTRAINT fk_event_outbox_withheld_reader FOREIGN KEY (reader)
        REFERENCES event_outbox_reader (reader) ON DELETE CASCADE,
    CONSTRAINT fk_event_outbox_withheld_contribution FOREIGN KEY (contribution_id)
        REFERENCES contribution (id) ON DELETE CASCADE
);
-- The erasure of a contribution finds its rows.
CREATE INDEX idx_event_outbox_withheld_contribution ON event_outbox_withheld (contribution_id);

COMMENT ON TABLE event_outbox_withheld IS 'The commit events a feed reader was not served, because the EHR carried a legal mark or an access rule denied the reader the data. Removed when the event is served or written again for the reader. Our own design (#8334).';
COMMENT ON COLUMN event_outbox_withheld.seq IS 'The event_outbox.seq the reader was not served.';
COMMENT ON COLUMN event_outbox_withheld.envelope IS 'The PHI-free envelope of the event, kept past the retention of its outbox row. No clinical content.';

ALTER TABLE event_outbox ADD COLUMN reader text;
COMMENT ON COLUMN event_outbox.reader IS 'The one reader an event is written again for, once it may read what it was not served before; NULL for every reader.';
COMMENT ON COLUMN event_outbox.committed_at IS 'When the row was written: the commit instant of the contribution, or for a row written again for one reader the instant of that. The retention counts from it.';
