- FerroEHR runs on PostgreSQL 18 as well as 19, and 19 stays the default in
  the compose files, the Helm chart and the `ferroehr-postgres` image. The
  boot gate accepts 18.0 and newer and refuses an older server naming both
  versions. On 19 every statement is unchanged; on 18 the store takes an 18
  form of the one PostgreSQL 19 statement form it uses
  (`INSERT ... ON CONFLICT DO SELECT`), chosen per connection from the server
  version, audit migration 0012 gives the search token function its 18 body,
  and every pooled session sets `jit = off`, the default 19 has. CI runs the
  whole suite on both releases; the statement budgets gate on 19 and are
  reported on 18. `GET /management/info` names `postgres_target` `18.0+`.
