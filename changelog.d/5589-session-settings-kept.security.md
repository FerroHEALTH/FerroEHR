- FerroEHR needs database connections that keep their session settings
  (GHSA-hfc3-cm3x-94h8, CWE-488). If your connections go through a pooler in
  transaction or statement mode, change it to session mode (PgBouncer's
  `pool_mode = session`), or connect to PostgreSQL directly, before you
  upgrade. `ferroehr db migrate`, `ferroehr db verify` and the start of the
  server check the addresses they connect on before anything in the schema
  changes, and end with exit status `78` and the configuration key when one
  does not keep them. The book's page "Running several instances" says what a
  pooler must keep and how many connections it needs.
