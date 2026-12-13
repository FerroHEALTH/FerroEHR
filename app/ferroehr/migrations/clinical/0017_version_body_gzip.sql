-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- clinical: a version's canonical body stored as one gzip member (#7558).
--
-- version.body becomes bytea holding one gzip member (RFC 1952) of the
-- canonical JSON bytes, so a read moves the compressed bytes from the store
-- and a client that accepts gzip receives them as they are (RFC 9110
-- §8.4.1). PostgreSQL has no inflater, so no statement reads the body: what
-- the commit guard compares is read off the root node row. The party schema
-- keeps its bodies as text, which its statements read as JSON; each domain's
-- statements run on its own pool, so a writer binds the type its schema
-- stores.
--
-- The rows already stored are rewritten here as gzip members of stored
-- (uncompressed) deflate blocks, which every inflater reads (RFC 1951
-- §3.2.4); crc32() is PostgreSQL 18's.
--
-- No openEHR spec governs storage: our own design.
--
-- Runs with search_path = clinical, ext, public.

-- Four little-endian bytes of the low 32 bits of n.
CREATE FUNCTION pg_temp.le32(n bigint) RETURNS bytea
LANGUAGE sql IMMUTABLE
RETURN set_byte(set_byte(set_byte(set_byte('\x00000000'::bytea,
           0, (n & 255)::int), 1, ((n >> 8) & 255)::int),
           2, ((n >> 16) & 255)::int), 3, ((n >> 24) & 255)::int);

-- One gzip member of plain in stored deflate blocks of at most 65535 bytes.
CREATE FUNCTION pg_temp.gzip_stored(plain bytea) RETURNS bytea
LANGUAGE sql IMMUTABLE
RETURN '\x1f8b08000000000000ff'::bytea
    || (SELECT string_agg(
               set_byte(substring(pg_temp.le32(0) FROM 1 FOR 1), 0,
                        CASE WHEN b.start + 65535 >= length(plain) THEN 1 ELSE 0 END)
               || substring(pg_temp.le32(b.len) FROM 1 FOR 2)
               || substring(pg_temp.le32(65535 - b.len) FROM 1 FOR 2)
               || substring(plain FROM b.start + 1 FOR b.len),
               ''::bytea ORDER BY b.start)
          FROM (SELECT s AS start, least(65535, length(plain) - s) AS len
                  FROM generate_series(0, greatest(length(plain) - 1, 0), 65535) AS s) AS b)
    || pg_temp.le32(crc32(plain))
    || pg_temp.le32(length(plain));

ALTER TABLE version
    ALTER COLUMN body TYPE bytea USING pg_temp.gzip_stored(convert_to(body, 'UTF8'));

COMMENT ON COLUMN version.body IS 'One gzip member (RFC 1952) of the version''s canonical openEHR JSON bytes, served by point reads without re-aggregation and to a client that accepts gzip as it is; NULL on a logical delete. Our own storage design (#7558).';
