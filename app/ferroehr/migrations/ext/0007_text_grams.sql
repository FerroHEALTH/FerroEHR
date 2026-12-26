-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- ext: the runs of three characters a text holds, which an index over them
-- finds a part of the text by.
--
-- A text that matches a pattern holds every run of characters the pattern
-- names, so it holds every three characters in a row of each run
-- (crate::aql::sql::grams). Each run is one bigint, the three code points of
-- 21 bits each, so no two runs share a number. The characters are taken as
-- they are, case and accents included, as AQL's LIKE compares them. A run of
-- digits, dots and hyphens alone is left out: a date has no other, and no search
-- enters by one. A text with no run answers NULL, which keeps it out of the
-- partial index.
--
-- The function needs no extension: pg_trgm folds the case of every text and is
-- not installed everywhere the CDR runs. IMMUTABLE and STRICT, which the
-- partial index over it needs (PostgreSQL 18, "Partial Indexes"). It splits the
-- text once, so its cost grows with the length of the text; COST tells the
-- planner to test a pattern before it.
--
-- The default privileges of 0005 grant it to the runtime roles.
--
-- No openEHR spec governs access paths: our own design.
--
-- Runs with search_path = ext.

CREATE FUNCTION text_grams(found text)
RETURNS bigint[]
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE COST 1000
RETURN NULLIF(ARRAY(
    SELECT DISTINCT (ascii(run.a)::bigint << 42) | (ascii(run.b)::bigint << 21) | ascii(run.c)::bigint
    FROM (SELECT s.letter AS a,
                 lead(s.letter, 1) OVER (ORDER BY s.at) AS b,
                 lead(s.letter, 2) OVER (ORDER BY s.at) AS c
          FROM string_to_table(found, NULL) WITH ORDINALITY AS s (letter, at)) AS run
    WHERE run.c IS NOT NULL
      AND translate(run.a || run.b || run.c, '0123456789.-', '') <> ''), '{}'::bigint[]);
COMMENT ON FUNCTION text_grams(text) IS
    'Every three characters in a row of a text, each as one bigint of three code points, those of digits, dots and hyphens alone left out, NULL for none; the expression idx_node_hot_value_grams indexes (our own storage design).';
