-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: the source side of the standalone PARTY_RELATIONSHIP versions
-- (#7190).
--
-- RM demographic master02-demographic_package.adoc §Party Relationships
-- stores a relationship in the data of its source party, and the invariant
-- PARTY_RELATIONSHIP.Source_valid asks that the source's relationships hold
-- it. A relationship FerroEHR stores in a version container of its own is
-- shown in the relationships of its source party when that party is read,
-- as it stands now or as it stood at an instant. This index names the
-- relationship versions by the root of their source id, as
-- party_relationship_target does for the target side, so a party read is
-- one index probe and never a walk of every relationship.
--
-- No openEHR spec governs the index: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE INDEX idx_version_relationship_source ON version
    (lower(split_part((body::jsonb) -> 'source' -> 'id' ->> 'value', '::', 1)))
    WHERE kind = 'PARTY_RELATIONSHIP' AND body IS NOT NULL;
COMMENT ON INDEX idx_version_relationship_source IS
    'The standalone PARTY_RELATIONSHIP versions by the root of their source id: what a party read reads to show the relationships whose source it is (#7190).';
