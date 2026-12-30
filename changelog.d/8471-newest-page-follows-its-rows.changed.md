- A query for the newest compositions of all records, sorted by their start time
  with a `LIMIT`, reads the compositions of its page and no longer more as the
  store grows. Before, a store that grew between two updates of the planner
  statistics could read every composition for a page of ten. The answer is
  unchanged.
  PostgreSQL also plans such a page once per connection and no longer on every
  call, when its `LIMIT` is 5, 10, 20, 25, 50, 100, 200 or 500 and it has no
  offset.
- After an import that registers many EHRs before their compositions, the
  server refreshes the planner statistics as the compositions arrive. Before,
  the first pages of the newest compositions could sort every composition until
  they were a tenth of all stored rows.
