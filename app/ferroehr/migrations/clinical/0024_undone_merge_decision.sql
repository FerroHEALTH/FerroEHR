-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: what a person decided on a document written while two patients were
-- merged (#8332).
--
-- It names the merge by its id alone and no person: whose the records are stays
-- in the party domain. No openEHR spec governs it: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE undone_merge_decision (
    -- pmir_merge.id of the party domain.
    merge_id   uuid NOT NULL,
    ehr_id     uuid NOT NULL,
    -- The versioned object decided on.
    vo_id      uuid NOT NULL,
    -- 'leave': it stands where it belongs.
    decision   text NOT NULL,
    reason     text NOT NULL,
    decided_by text NOT NULL,
    decided_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT pk_undone_merge_decision PRIMARY KEY (merge_id, vo_id),
    CONSTRAINT ck_undone_merge_decision CHECK (decision IN ('leave')),
    CONSTRAINT fk_undone_merge_decision_ehr FOREIGN KEY (ehr_id)
        REFERENCES ehr (id) ON DELETE CASCADE
);
CREATE INDEX ix_undone_merge_decision_ehr ON undone_merge_decision (ehr_id);
COMMENT ON TABLE undone_merge_decision IS 'What a person decided on a document written while two patients were merged; no openEHR spec governs it, our own design.';
