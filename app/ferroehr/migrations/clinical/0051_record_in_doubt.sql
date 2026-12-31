-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: the records a question of the Patient Identity Registry concerns: whose a
-- pseudonym is that was made while two patients were held for one (#8840).
--
-- The question stands in the party domain. Whoever opens a record of one of the
-- patients is told, a new document is refused in the record nobody can place, and a
-- restriction of either patient reaches that record. All three are read here, by the
-- subject reference the EHR has anyway, and no row names a person. The server writes
-- the rows from the questions, so a store that lost them gets them back.
--
-- No openEHR spec governs it: our own design.
--
-- Runs with search_path = clinical, ext, public.

CREATE TABLE record_doubt (
    -- The question, pmir_question.id of the party domain.
    question  uuid NOT NULL,
    -- The subject reference of the record, its value in lower case.
    namespace text NOT NULL,
    value     text NOT NULL,
    -- 'own': the record of a patient the one in doubt can be of. 'kept': the one in
    -- doubt, which a patient keeps until the answer. 'closed': one that opens for no
    -- patient, in doubt or with an answer that is not worked in yet. 'nobody': one of
    -- which nobody can tell any more whose it is. 'answered': one the answer gave to a patient. 'holder': another
    -- record of that patient.
    standing  text NOT NULL,
    -- Since when the question stands, or since when it is answered.
    since     timestamptz NOT NULL,
    -- When this store learned what the record is to the question.
    told_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (question, namespace, value),
    CONSTRAINT ck_record_doubt_standing CHECK (standing IN ('own', 'kept', 'closed', 'nobody', 'answered', 'holder')),
    CONSTRAINT ck_record_doubt_value CHECK (value = lower(value))
);
CREATE INDEX ix_record_doubt_subject ON record_doubt (value, namespace);
COMMENT ON TABLE record_doubt IS 'The records a pseudonym in question concerns, by their subject reference, from pmir_question of the party domain; no openEHR spec governs it, our own design (#8840).';

-- A restriction a record that opens for no patient has because a patient it can be of has
-- one. It ends with that one, or once the record turns out to be somebody else's.
ALTER TABLE restriction ADD COLUMN follows uuid;
COMMENT ON COLUMN restriction.follows IS 'The restriction of a patient the record can be of, or turned out to be of, which this one follows; NULL for one somebody asked for. Our own design (#8840).';
CREATE INDEX ix_restriction_follows ON restriction (follows) WHERE follows IS NOT NULL AND lifted_at IS NULL;

DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE record_doubt TO ferroehr_clinical;
    ELSE
        RAISE NOTICE 'skipping the grants of the records in doubt (roles absent: see the role block NOTICE of ext)';
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_clinical_reader') THEN
        GRANT SELECT ON TABLE record_doubt TO ferroehr_clinical_reader;
    END IF;
END $do$;
