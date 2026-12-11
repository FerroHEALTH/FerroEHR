- After an archive load (`load_ehrs`) and after `scaleseed seed`, the server
  analyzes every clinical and party table, so the first queries after a bulk
  load plan on current statistics. After the migrations and every hour it
  also analyzes every table whose changed rows passed the point at which
  autovacuum would analyze it. The migrations grant the serving roles
  `MAINTAIN` on every table of their store, which `ANALYZE` needs.
