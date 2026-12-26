- **Breaking:** an AQL path through a list inside one entry answers a row per element, where it answered one cell with an array. This holds for the participations of a context, links, term mappings, the identifiers of a person, other reference ranges, feeder audit ids, the references of a folder, and the items and other lists of an access-log entry. Paths over the same list read the same element in `SELECT`, `WHERE` and `ORDER BY`, and an empty list answers one row with a `null` cell. AQL 1.1.0 leaves this open. Check these in your queries, the stored ones included:
  - A query that selects such a list returns more rows, each cell with one value and no array. Two different lists in one query return every combination of their elements, and `LIMIT` counts these rows.
  - Two conditions on one list hold for one element together: a visit with a surgeon A and an anaesthetist B no longer matches "a surgeon" and "named B".
  - `NOT (path = 'x')` holds when some element differs from `x`, where it held when none was `x`. For "none is `x`" write `NOT EXISTS` with a predicate on the list, such as `NOT EXISTS c/links[target/value = 'x']`.
  - `COUNT`, `MIN`, `MAX`, `SUM` and `AVG` over a list read the elements the `WHERE` clause keeps, where they read all elements of a matching entry.
  - In a query over the access log, a condition on an empty list is unknown, as in every other query, where it was false.

  The attestations of a version (`v/attestations`) still answer one cell.
