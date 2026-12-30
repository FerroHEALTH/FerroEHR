-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: an ORGANISATION is found by the identifier it is a provider by.
--
-- The commit of a care relationship finds its provider by issuer and id, and
-- the commit of an ORGANISATION asks whether another one holds its identifier.
-- Both read one key of this index and no longer every row. It is not unique:
-- a store may hold two ORGANISATIONs of one identifier.
--
-- The build reads one row for each ORGANISATION and holds their commits back
-- meanwhile. No openEHR spec governs indexes: our own design.
--
-- Runs with search_path = party, ext, public.

CREATE INDEX ix_binding_provider_identifier ON binding_provider (issuer, id);
