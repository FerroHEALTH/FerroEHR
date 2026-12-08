-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: memberships are relationships of their own (#7192).
--
-- The draft access control package stores every coded relationship one by
-- one (The Relationship Store, AC-7), so a membership is a PARTY_RELATIONSHIP
-- in a version container of its own whose source is the member, and a party
-- version holds none. A store written before holds memberships in their
-- member's head; the server moves them at its next boot, once, while this
-- file leaves the step pending, and deletes the row when no party is left to
-- move. binding_membership is filled from the standalone relationships.
--
-- No openEHR spec governs an upgrade or the side table: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE TABLE party_pending_step (
    step          text PRIMARY KEY,
    pending_since timestamptz NOT NULL DEFAULT now()
);
COMMENT ON TABLE party_pending_step IS 'The data steps of an upgrade the server has still to run at its boot, one row each until the step completes. Our own design (#7192).';
COMMENT ON COLUMN party_pending_step.step IS 'The step: memberships_apart stores the memberships party heads hold as PARTY_RELATIONSHIPs of their own.';

INSERT INTO party_pending_step (step) VALUES ('memberships_apart');

COMMENT ON TABLE binding_membership IS 'The live members of each GROUP of the mapped group template, from the standalone PARTY_RELATIONSHIPs of the membership archetype whose source is a live member PERSON and whose target is the GROUP. No openEHR spec governs it, our own design (#7192).';

-- A membership the step moves is committed by the server, and its writer, the
-- one a caller is never admitted on when it is the caller itself (draft
-- decision procedure, Writing Relationships), stays the committer of the
-- party version that held it: each version so committed names that writer
-- here, which the caller facts read in place of the commit audit's committer
-- while the version is the relationship's head.
CREATE TABLE binding_carried_writer (
    vo_id       uuid NOT NULL,
    sys_version integer NOT NULL,
    writer_id   uuid,
    CONSTRAINT pk_binding_carried_writer PRIMARY KEY (vo_id, sys_version)
);
COMMENT ON TABLE binding_carried_writer IS 'The writer of a relationship version the server committed for another party (the memberships_apart step): the committer of the party version that held it, NULL when that committer named none. Our own design (#7192).';
