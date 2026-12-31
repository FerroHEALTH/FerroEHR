-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: what ends a hold or a restriction waits for no journal of withdrawals
-- (#8664), and the oldest act that waits is known (#8660).
--
-- Regulation (EU) 2025/327 Art. 3(1) gives a person access to a result at once, and
-- Art. 3(3) allows a delay only until it can be explained. The lift of a restriction
-- (GDPR Art. 18(3)) ends one in the same way. Neither takes anything from the person, so
-- each leaves its note and is done also while the journal cannot be written; the line
-- follows. An act that begins a hold or a restriction is refused then, as before.
--
-- No openEHR spec governs a restore: our own design.
--
-- Runs with search_path = clinical, ext, public.

-- The constant now() of the statement rewrites no row (PostgreSQL ALTER TABLE, ADD COLUMN).
ALTER TABLE withdrawal ADD COLUMN noted_at timestamptz NOT NULL DEFAULT now();
COMMENT ON COLUMN withdrawal.noted_at IS 'When the newest act on the object was taken up here, so that an operator learns since when one waits for its line. Our own design (#8660).';

-- A second argument says that the act ends something: it is noted and never refused.
CREATE OR REPLACE FUNCTION withdrawal_noted() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = clinical, pg_catalog
    AS $$
BEGIN
    INSERT INTO withdrawal_note (object_id)
    SELECT COALESCE((to_jsonb(NEW) ->> TG_ARGV[0])::uuid,
                    '00000000-0000-0000-0000-000000000000')
      FROM withdrawal_head h WHERE h.kept AND (TG_NARGS > 1 OR NOT h.refusing);
    IF NOT FOUND AND (SELECT h.kept FROM withdrawal_head h) THEN
        RAISE EXCEPTION 'the journal of withdrawals cannot be written, so nothing was changed'
            USING ERRCODE = 'FE361';
    END IF;
    RETURN NULL;
END;
$$;
COMMENT ON FUNCTION withdrawal_noted() IS 'Notes in withdrawal_note the EHR an act was about; while the journal cannot be written it refuses the act, but not one that ends a hold or a restriction. Our own design (#8361, #8664).';

DROP TRIGGER restriction_withdrawn ON restriction;
CREATE TRIGGER restriction_placed AFTER INSERT ON restriction
    FOR EACH ROW EXECUTE FUNCTION withdrawal_noted('ehr_id');
CREATE TRIGGER restriction_lifted AFTER UPDATE ON restriction
    FOR EACH ROW WHEN (OLD.lifted_at IS NULL AND NEW.lifted_at IS NOT NULL)
    EXECUTE FUNCTION withdrawal_noted('ehr_id', 'ends');
CREATE TRIGGER restriction_changed AFTER UPDATE ON restriction
    FOR EACH ROW WHEN (NOT (OLD.lifted_at IS NULL AND NEW.lifted_at IS NOT NULL))
    EXECUTE FUNCTION withdrawal_noted('ehr_id');

DROP TRIGGER access_delay_released ON access_delay;
CREATE TRIGGER access_delay_released AFTER UPDATE OF released_at ON access_delay
    FOR EACH ROW WHEN (OLD.released_at IS NULL AND NEW.released_at IS NOT NULL)
    EXECUTE FUNCTION withdrawal_noted('ehr_id', 'ends');
CREATE TRIGGER access_delay_changed AFTER UPDATE OF released_at ON access_delay
    FOR EACH ROW WHEN (OLD.released_at IS NOT NULL
        AND OLD.released_at IS DISTINCT FROM NEW.released_at)
    EXECUTE FUNCTION withdrawal_noted('ehr_id');
