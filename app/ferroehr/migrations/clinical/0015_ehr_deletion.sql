-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the register of physically deleted EHRs (#7367).
--
-- A physical delete leaves no row of the EHR, so an EHR that was deleted and
-- one that never existed read alike, and a restricted one answers 404 as well
-- (EHDS Art. 8). The register keeps the id of each deleted EHR, the instant of
-- its deletion and the request id its access records carry, and nothing of
-- its content, so the controller's privacy function can tell a downstream
-- system that keeps derived data which EHRs are gone (GDPR Art. 17, Art. 19).
--
-- No openEHR spec governs physical deletion: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE ehr_deletion (
    ehr_id     uuid        NOT NULL,
    deleted_at timestamptz NOT NULL DEFAULT now(),
    request_id text,
    CONSTRAINT pk_ehr_deletion PRIMARY KEY (ehr_id)
);

COMMENT ON TABLE ehr_deletion IS 'One row per physically deleted EHR: its id, when it was deleted and the request id of the deletion''s access records. No content of the EHR. Read by the admin existence check. Our own design (#7367).';
COMMENT ON COLUMN ehr_deletion.request_id IS 'The X-Request-Id of the request that deleted the EHR, which its access records carry; NULL for a deletion outside a request.';
