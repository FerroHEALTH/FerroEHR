- **A migration that waits for a table no longer holds up the servers that run.** While a long
  transaction holds a table that a migration alters, the migration now waits two seconds, lets the
  reads and writes behind it pass and tries again once that transaction has ended, where they
  waited for as long as it lasted. The log names the table and the transaction, and every 30
  seconds the migration that runs and the tables on which reads or writes wait for it. Five minutes
  after the first refusal of a migration the start ends with exit status `75`, nothing of that
  migration is applied, and the chart's migration Job fails at once. Give `helm upgrade` a
  `--timeout` above `migrations.job.activeDeadlineSeconds`, such as `15m`. A `lock_timeout` set on
  the migrator role or its DSN still counts, and no longer ends a replica that waits for another
  one to finish the migrations.
