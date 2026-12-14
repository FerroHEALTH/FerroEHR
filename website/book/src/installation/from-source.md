# From source

You can build the `ferroehr` binary yourself: for a platform without a
published image, for local development, or to run the test suite. This chapter
covers the prerequisites and the build. Most operators should prefer the
published container images ([Docker Compose](compose.md),
[Kubernetes & Helm](kubernetes.md)); build from source when you need to.

## Prerequisites

- **The pinned Rust toolchain.** The repository pins Rust **1.100.1** (edition
  2024) via `rust-toolchain.toml`, so `rustup` installs and selects it
  automatically the first time you build in the checkout; you do not choose a
  version by hand.
- **Docker:** required only for the integration tests, which spin up a real
  PostgreSQL 19 in a container.
- **`xmllint`:** required only for the canonical-XML tests.

## Building

From the repository root:

```shell
cargo build --workspace
```

To build just the server binary in release mode (what the container image
ships):

```shell
cargo build --release --locked -p ferroehr-server
```

The binary crate is `ferroehr-server`; the executable it produces is named
`ferroehr`, so the resulting binary is `target/release/ferroehr`. It links a
pure-Rust TLS stack (no OpenSSL, no JVM, no runtime dependencies) so it
drops into a minimal base image or runs directly on the host.

## Running the tests

```shell
cargo nextest run --workspace
```

Every database-backed test takes its database from a shared harness: one
PostgreSQL 19 server, one migrated template database, and a fast clone per
test. By default the harness starts (or re-adopts) a single reusable `postgres:19` container, so
Docker must be running; reclaim it afterwards with
`docker rm -f ferroehr-testkit-pg19`. To use a PostgreSQL 19 or 18 server you already
run instead, point the suite at it and Docker is not needed at all:

```shell
export FERROEHR_TEST_PG_URL='postgres://user:password@localhost:5432/postgres'
cargo nextest run --workspace
```

The role in that DSN must be allowed to `CREATE DATABASE`.

The statement budget tests (`statement_budget`) count the statements each
request runs through `pg_stat_statements`, so they need a server that loads it
with `pg_stat_statements.track = all`. Run the CI image built from
`docker/ci-postgres/Dockerfile`, or start your server with the settings that
file passes. On any other server they fail with a message that names it.

## Running the binary

The binary is configured entirely through `FERROEHR_*` environment variables
(see the [configuration reference](configuration.md)). At minimum it needs a
database URL:

```shell
export FERROEHR__DATABASE__URL='postgres://ferroehr:ferroehr@localhost:5432/ferroehr'
target/release/ferroehr
```

It runs its schema migrations at boot and then serves on the configured bind
address (default `0.0.0.0:8080`). That boot-time migration is a setting, not a
fixture: `[database] migrations = "verify"` makes the server issue no DDL at all, for a
deployment whose database role has none of those rights (see
[Operations](../database-operations.md#applying-migrations)).

Two global flags and three subcommand groups round the CLI out:

- `--config <path>` points at a configuration file, overriding
  `FERROEHR_CONFIG` (with neither, the server reads no file);
- `--set <key>=<value>` is a repeatable dotted-path override with the highest
  precedence of all (`--set database.connection_budget=60`);
- `ferroehr config check` validates the effective configuration and prints it
  redacted, exiting 0 when valid and 78 otherwise, the fastest way to test a
  deployment's configuration before starting it;
- `ferroehr db migrate` applies the embedded migrations and exits, the
  out-of-band schema step, run under a `ferroehr_migrator` DSN;
- `ferroehr db verify` checks, without issuing any DDL, that the database
  carries exactly this build's migrations, exiting 0 when it does;
- `ferroehr healthcheck` (used by the container healthcheck and Kubernetes
  exec probes) asks `GET /health/readiness` on the configured `server.listen`
  port over the loopback and exits 0 on `200`, 1 otherwise.

> [!NOTE]
> Building from source gives you the same binary the images use: the container
> Dockerfile pins its Rust version from the same `rust-toolchain.toml`, and CI
> cross-checks the two so they cannot drift.

## Build features

The server builds with two additive cargo features, both **on by default**:
`fhir` (the FHIR terminology providers, and the FHIR `AuditEvent` the audit
store, the audit feed and the ITI-81 retrieval carry), and `multimedia`
(`DV_MULTIMEDIA` externalization to S3-compatible object storage). Their
implementations live in a separate crate that the platform library pulls in
only when the matching feature is on, so a build without them contains none of
their code.

A slim build compiles them out entirely:

```bash
cargo build --release --locked -p ferroehr-server --no-default-features
```

A slim binary refuses loudly at boot if the configuration enables an
integration it was built without: `multimedia.enabled`, `[audit] enabled`
(the audit store writes each access-log entry with its FHIR projection), or a
configured external FHIR terminology provider. The in-process terminology
bundle remains available in slim builds.

> [!WARNING]
> Auditing is **on in the shipped defaults**, so a slim build refuses to
> start on an untouched configuration. To run one, disable it explicitly
> (`FERROEHR__AUDIT__ENABLED=false`); serving accesses the audit trail does
> not record is not a boot mode.
