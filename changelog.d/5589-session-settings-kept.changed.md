- FerroEHR needs database connections that keep their session settings. If your
  connections go through a pooler in transaction or statement mode, change it to
  session mode (PgBouncer's `pool_mode = session`), or connect to PostgreSQL
  directly, before you upgrade. `ferroehr db migrate`, `ferroehr db verify` and
  the start of the server check the addresses they connect on before anything in
  the schema changes, and end with exit status `78` and the configuration key
  when one does not keep them. The book's page "Running several instances" says
  what a pooler must keep and how many connections it needs.
- A schema preparation that waits for another session to finish its own says so
  in the log with that session's process id, and ends with exit status `75`
  after 30 minutes.
