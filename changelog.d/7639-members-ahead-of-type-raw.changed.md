- The canonical-JSON reader holds each member it reads ahead of an
  object's `_type` as its raw JSON text and decodes it once, instead of
  building a JSON tree of it first. Decoding the IPS composition with its
  members in PostgreSQL `jsonb` order makes 7,222 allocations instead of
  10,601, and with `_type` last in every object 22,948 instead of 33,065.
  A document in canonical order, `_type` first, decodes as before.
