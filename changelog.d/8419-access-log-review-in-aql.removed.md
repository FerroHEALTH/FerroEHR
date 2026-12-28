- **The access log is reviewed with AQL.** `GET /admin/access-log` is gone. An
  administrator asks the Query API for the entries across records, a page at a
  time with `offset` and `fetch`: `SELECT l FROM ACCESS_LOG_ENTRY l WHERE
  l/time_recorded/value >= $from AND l/time_recorded/value <= $to ORDER BY
  l/time_recorded/value DESC`, with `AND
  l/outcome/result/defining_code/code_string = 'refused'` for the refusals. The book
  has the path for each filter the endpoint took: the party, the login, the request
  and the record. AQL
  counts nothing of the log, so an application counts the rows of its own query.
  An entry that was removed is in no answer: `ferroehr access-log export` writes
  it with the log of its record, so only somebody who knows the record finds it. The viewer's review page lists the entries this
  way and shows no totals any more. `ferroehr pmir undone-merge` prints the AQL
  text that says who read a record, where it printed an address (#8419).
