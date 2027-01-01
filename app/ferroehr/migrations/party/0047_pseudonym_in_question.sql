-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- party: whose a pseudonym is that the Patient Identity Registry took away from a
-- patient (#8840).
--
-- A Registry that takes two patients apart may not know whose a pseudonym is that was
-- made while they were one. The record under it opens by neither one's number until
-- the Registry says whose it is.
--
-- No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).
--
-- Runs with search_path = party, ext, public.

CREATE TABLE pmir_question (
    id         uuid PRIMARY KEY,
    -- The pseudonym, as a record subject reference.
    namespace  text NOT NULL,
    value      text NOT NULL,
    -- 'open' while nobody knows whose it is, 'decided' once the Registry named its
    -- patient, 'nobody' once nobody can tell any more.
    state      text NOT NULL,
    -- The Registry's Patient.id of who has it; NULL for nobody, and while the Registry has
    -- not said it.
    holder_pix text,
    -- The Patient.ids of everyone it can be of.
    patients   text[] NOT NULL,
    -- Those of them whose own Patient says that they do not have it.
    without    text[] NOT NULL,
    -- When it was asked or decided: by the Registry's own word, else when the message
    -- that left it out was received.
    since      timestamptz NOT NULL,
    -- Whether the Registry said so, or a message left the pseudonym out without a word.
    stated     boolean NOT NULL,
    CONSTRAINT ck_pmir_question_state CHECK (state IN ('open', 'decided', 'nobody')),
    CONSTRAINT ck_pmir_question_holder CHECK (state <> 'nobody' OR holder_pix IS NULL)
);
CREATE UNIQUE INDEX uq_pmir_question_subject ON pmir_question (namespace, lower(value));
CREATE INDEX ix_pmir_question_patients ON pmir_question USING gin (patients);
COMMENT ON TABLE pmir_question IS 'Whose each pseudonym is that the Patient Identity Registry took away from a patient; no specification governs it, our own design (#8840).';

-- The pseudonyms the Registry announced last for the identity, as [[namespace, id], …]:
-- one that is left out later was taken away, and one never announced is not its.
ALTER TABLE pmir_identity ADD COLUMN announced jsonb NOT NULL DEFAULT '[]';
COMMENT ON COLUMN pmir_identity.announced IS 'The pseudonyms the Registry announced last for the identity, as [[namespace, id], …]. Our own design (#8840).';

-- An applied message keeps none of what it said, so what the PERSON of an identity
-- declares counts as announced, but for what a merge that stands brought.
UPDATE pmir_identity i
   SET announced = d.declared
  FROM (SELECT o.pix_id, jsonb_agg(jsonb_build_array(b.namespace, b.subject_id) ORDER BY b.ordinal) AS declared
          FROM pmir_identity o
               JOIN binding_record_subject b ON b.holder_id = o.person_id
         WHERE o.merged_into IS NULL
           AND NOT EXISTS (SELECT FROM pmir_merge m
                                  CROSS JOIN LATERAL jsonb_array_elements(m.subjects) s (subject)
                            WHERE m.survivor_pix = o.pix_id AND m.reverted_by IS NULL
                              AND s.subject ->> 0 = b.namespace
                              AND lower(s.subject ->> 1) = lower(b.subject_id))
         GROUP BY o.pix_id) d
 WHERE d.pix_id = i.pix_id;

-- A patient whose PERSON was erased keeps no pseudonym in the register, and no question
-- somebody else answers names them. One that can still be theirs stays, since the record
-- under it does, and goes with that record.
CREATE FUNCTION pmir_identity_forgotten() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path = party, pg_catalog
    AS $$
BEGIN
    NEW.announced := '[]';
    UPDATE pmir_question SET patients = array_remove(patients, NEW.pix_id),
                             without = array_remove(without, NEW.pix_id)
     WHERE patients @> ARRAY[NEW.pix_id] AND state = 'decided'
       AND (holder_pix <> NEW.pix_id OR NEW.pix_id = ANY (without));
    RETURN NEW;
END;
$$;
COMMENT ON FUNCTION pmir_identity_forgotten() IS 'Keeps no pseudonym of a patient whose PERSON was erased in the register of the identity feed. Our own design (#8840).';
CREATE TRIGGER pmir_identity_forgotten BEFORE INSERT OR UPDATE ON pmir_identity
    FOR EACH ROW WHEN (NEW.erased_at IS NOT NULL AND NEW.person_id IS NULL)
    EXECUTE FUNCTION pmir_identity_forgotten();
-- PUBLIC holds EXECUTE by default, which would reach across the domains.
REVOKE ALL ON FUNCTION pmir_identity_forgotten() FROM PUBLIC;

DO $do$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party') THEN
        GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE pmir_question TO ferroehr_party;
    ELSE
        RAISE NOTICE 'skipping the grants of the pseudonym questions (roles absent: see the role block NOTICE of ext)';
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'ferroehr_party_reader') THEN
        GRANT SELECT ON TABLE pmir_question TO ferroehr_party_reader;
    END IF;
END $do$;
