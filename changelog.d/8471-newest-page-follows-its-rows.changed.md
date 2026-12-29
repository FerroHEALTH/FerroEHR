- A query for the newest compositions of all records, sorted by their start time
  with a `LIMIT`, reads the compositions of its page and no longer more as the
  store grows. Before, a store that grew between two updates of the planner
  statistics could read every composition for a page of ten. The answer is
  unchanged.
