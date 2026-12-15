# `testkit` — the shared test-database harness (tooling, not part of the app)

One PostgreSQL 19 server + one migrated **template database** per migration
fingerprint + one `CREATE DATABASE … TEMPLATE` clone per test. Every
DB-backed test in the workspace gets its database from `testkit::db()`
(migrated clone) or `testkit::empty_db()` (bare clone) — never by starting its
own container or running its own migrations.

- **Server resolution:** `FERROEHR_TEST_PG_URL` (CI, local dev server) →
  else the reusable named container `ferroehr-testkit-pg19` (testcontainers
  `reusable-containers`; deliberately left running across runs — reclaim
  with `docker rm -f ferroehr-testkit-pg19`). The container runs the
  non-durable settings the PostgreSQL docs describe for throwaway data
  (`fsync=off` etc.) — never copy those flags anywhere near production
  config — with `pg_prewarm` loaded as every FerroEHR server loads it, and
  `pg_stat_statements` loaded at `track = all` for the
  statement budget test of `ferroehr-rest` (#5885; CI's server gets the same
  from `docker/ci-postgres/Dockerfile`), and an **explicit `/dev/shm` size** (`with_shm_size`, 1 GiB;
  the image default is 64 MB, see the failure mode below). The shm size is
  applied at container CREATION: a container that already exists is adopted
  as-is, so changing the value or the settings needs
  `docker rm -f ferroehr-testkit-pg19`.
- **The isolated cluster (#7198):** a test whose assertion reads state
  PostgreSQL keeps for the whole cluster (the oldest snapshot's `xmin`,
  which the access log's frontier waits on, or the WAL, whose commit records
  name no database) takes its database from `testkit::isolated::db()` and is
  listed in the nextest group `isolated-cluster` (`.config/nextest.toml`,
  `max-threads = 1`), both profiles. The cluster is
  `FERROEHR_TEST_PG_ISOLATED_URL` (CI's second service container, port 5433,
  in the `test (pg19)` and coverage jobs) or the reusable container
  `ferroehr-isolated-pg19`, a name that does not contain the shared container's (Docker's `name` filter matches a substring, so testcontainers would otherwise hand the shared harness this container). `isolated::db()` refuses a test nextest
  runs in another group. On the shared server every other test's
  transactions enter those figures, so a bound on them flakes there; the fix
  is this isolation, never a retry or a looser bound.
- **Clone lifetime:** each clone is leased to its process by a session-level
  advisory lock (`CLONE_LEASE_CLASS`, keyed by the name's random suffix),
  held on a connection of its own from before the clone exists until the
  guard drops or the process ends. `TestDb::drop` only closes that
  connection and returns at once; the next startup sweep drops the clone. It
  never runs `DROP DATABASE` itself: a drop waits until every backend on the
  server accepts a barrier, and a backend whose client is a task of the
  runtime the drop blocks never does, so the drop would wait for the
  server's `authentication_timeout` (#6367).
- **Sweep:** every test process reclaims stale harness databases **once, at
  server acquisition, before it hands out any clone** — every clone whose
  lease is free (its guard dropped or its process ended, however young it is), a clone name with
  no lease key past a short grace window, plus templates of other migration fingerprints stamped
  complete longer ago than their own grace window (or not stamped with a
  build time), so concurrent suites from different fingerprints on one server
  stop rebuilding each other's templates. Drops are
  **force-free on purpose**: a clone another process is still connected to is
  refused with SQLSTATE `55006` and skipped as benign (never
  `WITH (FORCE)`: that would tear a live test's database out from under it),
  and a later sweep takes it. After a full run, the clones of the processes
  that ended after the run's last sweep remain, and the next run's first
  sweep drops them. `testkit::sweep_stale()` is the manual entry point.
- **Template discipline:** the template is migrated by the platform
  library's own `db::run_migrations` and keyed on
  `db::migration_fingerprint()`; completion is stamped as the database
  comment, with the fingerprint and the build time. Never connect to the template outside the build path — an open
  connection blocks every clone (PostgreSQL docs § CREATE DATABASE).
- **Isolation is per-database, not per-server.** A test that needs
  server-global state (ALTER SYSTEM, cross-database assertions) does not
  belong on the shared server — flag it instead of hacking around the
  harness. The single exception is testkit's OWN gate
  (`tools/testkit/tests/it/harness.rs`), which must assert on cluster-wide state
  (the sweep) — it does so under uniquely named databases in the
  `ferroehr_tk_*` namespace so parallel processes cannot collide.
- **Dependency shape:** `testkit → ferroehr` (normal dep); the app crates'
  tests consume testkit as a dev-dependency. The `ferroehr` ↔ `testkit`
  dev-dependency cycle is deliberate and cargo-legal — do not "fix" it.
- Failures are typed (`TestkitError`) and always mean broken test
  infrastructure, never application behaviour — call sites `.expect()`.
- Gates: `cargo clippy -p testkit --all-targets` +
  `cargo nextest run -p testkit`.

## Failure mode: shared memory exhausted by leaked clones

**Symptom.** Every DB-backed test in the workspace fails — even a single one
run in isolation — with

```
could not resize shared memory segment "/PostgreSQL.<n>" to <n> bytes:
No space left on device
```

and `docker exec ferroehr-testkit-pg19 df -h /dev/shm` shows `/dev/shm` nearly
full at idle.

**Cause.** Leaked clone databases accumulating on the reusable container
(observed 2026-07-25: ~2957 `ferroehr_tk_*` clones). PostgreSQL keeps its
cumulative statistics in shared memory, sized per database/relation, and
allocates them from *dynamic* shared memory — POSIX shared memory under
`/dev/shm` on Linux (`dynamic_shared_memory_type = posix`; PostgreSQL docs
§ Resource Consumption). Thousands of databases fill the container's 64 MB
default `/dev/shm`, after which *every* DSM allocation fails, including the
ones ordinary queries need. The database count is the cause; the error is a
symptom of the shm ceiling.

**Recovery.** Nothing to do by hand in the normal case: the startup sweep
reclaims unused stale clones on the next test process, and the container is
created with a 1 GiB `/dev/shm`. To force it: `testkit::sweep_stale()`, or
drop every `ferroehr_tk_*` database except the live `ferroehr_tk_tpl_*` template
and restart the container (`docker restart ferroehr-testkit-pg19`) so the
statistics area is rebuilt. A pre-existing container still carries the old
64 MB — `docker rm -f ferroehr-testkit-pg19` to recreate it with the explicit
size.

**Prevention (in place).** Explicit `--shm-size` on the container (the
official `postgres` image documents exactly this knob:
<https://hub.docker.com/_/postgres>) plus the once-per-process startup sweep,
so unused clones cannot accumulate across runs. Never "fix" a red DB-backed
suite by weakening a test — check `/dev/shm` and the clone count first.
