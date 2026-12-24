- **A request that is ambiguous or malformed is refused with a 400 that says
  why.** It got an answer that left something out, and nothing said so:
  - a directory `path` that fits more than one folder, because folders beside
    each other share a name, read the first; an empty segment (`a//b`, `a/`) was
    skipped;
  - a query parameter given twice, on the extension routes and on the URL of a
    `POST` query, kept one of its values, and so did an AQL parameter given both
    as `x` and `$x`, or both beside and inside `query_parameters`;
  - a negative or malformed `offset` or `fetch` read as the default on the
    contribution list, and a negative one on the template lists;
  - `If-Match` took a version number alone and a lower-case `w/`. A header
    given twice counted by its first line, and one that is not text counted as
    absent where the header is optional, so the write ran without that check.
