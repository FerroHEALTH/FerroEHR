-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: what a commit accepted without anyone checking it (#8189).
--
-- A COMPOSITION can hold a code nobody could judge: its terminology has
-- another name than the ones the template constrains it to, and two names can
-- mean one terminology (BASE base_types master05, "Equivalence"). The commit
-- is accepted and its answer counts such codes; this row lists them, so a
-- reader of the version finds them later and a site can check them again.
--
-- One row per version that has any, written in the transaction that writes the
-- version. A version without a row had nothing to say, or was committed before
-- this table existed. Like a node row it has no foreign key into version, whose
-- check would run once for every version of a deleted EHR, almost none of which
-- has a notice: the statement that deletes the versions of an EHR deletes the
-- rows, and the tier of a version is its own.
--
-- No openEHR spec governs notices: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE version_notice (
    vo_id       uuid    NOT NULL,
    sys_version integer NOT NULL,
    notices     jsonb   NOT NULL,
    CONSTRAINT pk_version_notice PRIMARY KEY (vo_id, sys_version),
    CONSTRAINT ck_version_notice_notices CHECK (
        jsonb_typeof(notices) = 'array' AND notices <> '[]'::jsonb
    )
);

COMMENT ON TABLE version_notice IS 'What a commit accepted without anyone checking it, one row per version that has any: the codes whose terminology has another name than the template constrains them to. Written with the version and deleted by the statement that deletes the EHR. Our own design (#8189).';
COMMENT ON COLUMN version_notice.notices IS 'The notices, a non-empty JSON array of the objects the notices resource serves. Clinical content: it holds codes of the version.';
