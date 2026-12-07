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
-- as it stands now or as it stood at an instant, so a party read finds the
-- relationship versions by the container their source names.
--
-- The party domain holds no EHR, so idx_version_hot_ehr serves its versions
-- by kind alone. It takes the source container of a PARTY_RELATIONSHIP
-- version as a third key column, NULL for every other kind, so a commit
-- writes the one index entry it wrote before and no index of its own; the
-- cold tier, which no commit writes, gets a partial index of the same key.
-- The key is the lower-case root of source.id when it is a UUID, as
-- crate::party_binding::derive::container reads a party container.
--
-- No openEHR spec governs the index: our own design.
--
-- Runs with search_path = party, ext, public.

DROP INDEX idx_version_hot_ehr;
CREATE INDEX idx_version_hot_ehr ON version_hot (ehr_id, kind, (
    CASE WHEN kind = 'PARTY_RELATIONSHIP'
          AND lower(split_part((body::jsonb) -> 'source' -> 'id' ->> 'value', '::', 1))
              ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
         THEN lower(split_part((body::jsonb) -> 'source' -> 'id' ->> 'value', '::', 1))::uuid
    END));
COMMENT ON INDEX idx_version_hot_ehr IS
    'The versions of the party domain by kind, and a PARTY_RELATIONSHIP version by the container its source names: what a party read reads to show the relationships whose source it is (#7190).';
CREATE INDEX idx_version_cold_relationship_source ON version_cold ((
    CASE WHEN kind = 'PARTY_RELATIONSHIP'
          AND lower(split_part((body::jsonb) -> 'source' -> 'id' ->> 'value', '::', 1))
              ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
         THEN lower(split_part((body::jsonb) -> 'source' -> 'id' ->> 'value', '::', 1))::uuid
    END)) WHERE kind = 'PARTY_RELATIONSHIP';
COMMENT ON INDEX idx_version_cold_relationship_source IS
    'The archived PARTY_RELATIONSHIP versions by the container their source names, as idx_version_hot_ehr keys the live ones (#7190).';
