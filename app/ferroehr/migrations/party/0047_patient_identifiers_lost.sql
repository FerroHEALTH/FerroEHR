-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the patient identifiers a refill lost are written back once (#8881).
--
-- A refill of the party binding by a release candidate up to 6.0.0-rc22 empties
-- binding_patient_identifier, and a patient is then not found by their number. This
-- file looks once whether a PERSON that is not logically deleted holds no row there,
-- and if so leaves the step open. SQL cannot read the configured patient template, so
-- a PERSON with no number opens it too. The server then derives the rows from the
-- stored PERSONs in the background, one PERSON in each transaction, and closes the
-- step when it has passed every one.
--
-- The look reads the head table once at most and holds no commit back.
--
-- No openEHR spec governs an upgrade or the table: our own design.
--
-- Runs with search_path = party, ext, public.

INSERT INTO party_pending_step (step)
SELECT 'patient_identifiers'
 WHERE EXISTS (SELECT 1 FROM vo_head h
                WHERE h.kind = 'PERSON' AND h.lifecycle_state <> '523'
                  AND NOT EXISTS (SELECT 1 FROM binding_patient_identifier b
                                   WHERE b.holder_id = h.vo_id));

COMMENT ON COLUMN party_pending_step.step IS 'The step: memberships_apart stores the memberships party heads hold as PARTY_RELATIONSHIPs of their own; head_archetypes fills the root archetype of the head rows that name none for content they have (#8463); patient_identifiers writes back the patient identifiers a refill lost (#8881).';
