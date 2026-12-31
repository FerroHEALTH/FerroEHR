-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: since when an act waits for its line in the journal of withdrawals, which an
-- operator is told while the journal cannot be written (#8660).
--
-- No openEHR spec governs a restore: our own design.
--
-- Runs with search_path = party, ext, public.

-- The constant now() of the statement rewrites no row (PostgreSQL ALTER TABLE, ADD COLUMN).
ALTER TABLE withdrawal ADD COLUMN noted_at timestamptz NOT NULL DEFAULT now();
COMMENT ON COLUMN withdrawal.noted_at IS 'When the newest act on the object was taken up here, so that an operator learns since when one waits for its line. Our own design (#8660).';
