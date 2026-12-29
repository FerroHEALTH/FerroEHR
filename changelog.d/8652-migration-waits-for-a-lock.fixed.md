- **A migration that waits for a table no longer holds up the servers that run.** While a long
  transaction holds a table that a migration alters, the migration now waits two seconds at a time
  and lets the reads and writes behind it pass, where they waited for as long as that transaction
  lasted. The log names the table and the transaction. After five minutes the start ends with exit
  status `75`, and nothing of the migration is applied. A `lock_timeout` set on the migrator role
  or its DSN still counts, and no longer ends a replica that waits for another one to finish the
  migrations.
