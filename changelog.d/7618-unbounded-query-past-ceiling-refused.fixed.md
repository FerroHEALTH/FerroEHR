- **A query that `query.max_result_rows` would cut short is refused, never
  answered with a silent subset.** A query whose AQL has no `LIMIT` and whose
  request has no `fetch` used to take the ceiling as its `LIMIT` and answer `200`
  with the first rows only, so a client could not tell the subset from the whole
  result. FerroEHR now reads one row past the ceiling: a result that fits is
  served whole, and a larger one is refused `400` with the same refusal as a
  `fetch` above the ceiling, naming the ceiling and how to page with `offset`
  and `fetch`. The ad hoc, stored, joined and access-log query paths all follow
  the rule.
