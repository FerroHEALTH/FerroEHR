-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: what a person decided on a document written while two patients were
-- merged (#8332).
--
-- It names the merge by its id alone and no person: whose the records are stays
-- in the party domain. It has no foreign key into ehr, whose check would run
-- for every deleted EHR, almost none of which has a decision: the statement that
-- deletes the EHR deletes the rows. No openEHR spec governs it: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE undone_merge_decision (
    -- pmir_merge.id of the party domain.
    merge_id   uuid NOT NULL,
    ehr_id     uuid NOT NULL,
    -- The versioned object decided on.
    vo_id      uuid NOT NULL,
    -- 'leave': it stands where it belongs; 'move': it goes to the other record.
    decision   text NOT NULL,
    reason     text NOT NULL,
    decided_by text NOT NULL,
    decided_at timestamptz NOT NULL DEFAULT now(),
    -- When the decision was carried out; NULL while a move is under way.
    done_at    timestamptz,
    -- A move: the EHR it goes to, the version copied and the version it became.
    to_ehr_id  uuid,
    moved_from text,
    moved_to   text,
    -- The connected system that wrote it, where a person moved it all the same.
    despite    text,
    -- Until when the request that carries the move out holds it.
    leased_until timestamptz,
    CONSTRAINT pk_undone_merge_decision PRIMARY KEY (merge_id, vo_id),
    CONSTRAINT ck_undone_merge_decision CHECK (
        (decision = 'leave' AND done_at IS NOT NULL AND to_ehr_id IS NULL)
        OR (decision = 'move' AND to_ehr_id IS NOT NULL AND moved_from IS NOT NULL
            AND (done_at IS NULL OR moved_to IS NOT NULL))
    )
);
CREATE INDEX ix_undone_merge_decision_ehr ON undone_merge_decision (ehr_id);
COMMENT ON TABLE undone_merge_decision IS 'What a person decided on a document written while two patients were merged; no openEHR spec governs it, our own design.';
