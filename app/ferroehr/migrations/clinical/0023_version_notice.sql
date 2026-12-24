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
-- this table existed. The foreign key carries the row across the tier move and
-- removes it with its version, so nothing else maintains it.
--
-- No openEHR spec governs notices: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE version_notice (
    tier        text    NOT NULL DEFAULT 'hot',
    vo_id       uuid    NOT NULL,
    sys_version integer NOT NULL,
    notices     jsonb   NOT NULL,
    CONSTRAINT pk_version_notice PRIMARY KEY (tier, vo_id, sys_version),
    CONSTRAINT ck_version_notice_tier CHECK (tier IN ('hot', 'cold')),
    CONSTRAINT ck_version_notice_notices CHECK (
        jsonb_typeof(notices) = 'array' AND notices <> '[]'::jsonb
    ),
    CONSTRAINT fk_version_notice_version FOREIGN KEY (tier, vo_id, sys_version)
        REFERENCES version (tier, vo_id, sys_version)
        ON DELETE CASCADE ON UPDATE CASCADE
);

COMMENT ON TABLE version_notice IS 'What a commit accepted without anyone checking it, one row per version that has any: the codes whose terminology has another name than the template constrains them to. Written with the version; carried across the tier move and removed with it by its foreign key. Our own design (#8189).';
COMMENT ON COLUMN version_notice.notices IS 'The notices, a non-empty JSON array of the objects the notices resource serves. Clinical content: it holds codes of the version.';
