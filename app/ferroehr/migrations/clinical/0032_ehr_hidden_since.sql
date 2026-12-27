-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: an EHR says since when a legal mark hides it (#8517).
--
-- The lift of the last mark writes the commits of the EHR to the change feed
-- again, and leaves out those a lift that was cut off wrote while the EHR was
-- hidden, which no reader was served. The date of a mark does not tell which
-- those are: an objection that was overridden and stands again keeps the date of
-- the first one (GDPR Art. 21(6)), and the events of its override were served in
-- between. A reader can hold a page of them and be refused the content.
--
-- The EHRs hidden when this runs are hidden from now on, which leaves out nothing.
--
-- No openEHR spec governs it: our own design.
--
-- Runs with search_path = clinical, ext, public.

ALTER TABLE ehr ADD COLUMN hidden_at timestamptz;
COMMENT ON COLUMN ehr.hidden_at IS 'Since when a restriction or an unoverridden research objection hides the EHR, without a break; NULL = none does. Our own design.';

UPDATE ehr SET hidden_at = now()
WHERE restricted_at IS NOT NULL
   OR (research_objected_at IS NOT NULL AND research_objection_ground IS NULL);
