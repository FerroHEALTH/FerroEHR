- The server checks at its start that every database connection keeps its
  session settings, and refuses to start, naming the domain, when one does
  not. Connect to PostgreSQL directly or through a pooler in session mode
  (PgBouncer's `pool_mode = session`); a pooler in transaction or statement
  mode is not supported. The book's page "Running several instances" says what
  a pooler must keep and how many connections it needs.
