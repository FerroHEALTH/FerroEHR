# cdr-benchmark campaign records (#6237)

Each section is one quiet-host campaign of cdr-benchmark v0.19.0 and the
capacity harness against a published FerroEHR image: a `main` image under
#6236, or a release candidate beside the previous release before a stable
tag. The figures change with the code: compare a later campaign against these
rows, never against an estimate. The newest campaign comes first.

**A benchmark record, not a conformance record.** No openEHR specification
governs how fast a CDR answers.

## Procedure (#7157)

A campaign runs from one checkout of this repository, and its record names
that checkout's commit as the harness revision. Both instruments are
committed and pinned at that revision:

- `scripts/perf/cdr-benchmark.sh arm` runs cdr-benchmark, built by
  `cdr-benchmark.sh install` from the tag and commit `docs/VERSIONS.md` pins,
  on the quickstart of the git ref of the image under test. Every server
  setting the campaign changes is written in that script: `[server.caller_rate]`
  removed, the local subject index, `database.max_connections` 20, the request
  log at `warn`, and, where the ref's server has the keys,
  `database.connection_budget` 70 and `[api] basic_issuer = "ferroehr"`. The
  last one lets FerroEHR 6 accept the committer placeholder of
  cdr-benchmark's FerroEHR preset (see the rc4 set-up below). Each run writes
  `<run>.record.json` with its throughput, the cores and memory of both
  containers and PostgreSQL's connections and waits, and `cdr-benchmark.sh
  summary` renders the runs as a table.
- Every `arm` run also records what PostgreSQL did per request
  (`scripts/perf/cdr-benchmark-profile.sh`, #7551). It brings PostgreSQL up
  alone, loads `pg_stat_statements`, `pg_walinspect` and `auto_explain` into
  every session, turns on PostgreSQL's own `jsonlog` collector and restarts
  PostgreSQL, all before the CDR's server starts, so the server never sees
  the restart. Over the measured window it reads
  `pg_stat_statements` with full statement text, `pg_stat_database`, the
  WAL by record type and by relation over the window's LSN range, the bytes
  on PostgreSQL's network interface, and the relation sizes
  (`<run>.pg-profile.json`). After the window a short sampled run
  (`--ehrs 12 --seed 4242 --workers 4`) logs every statement's
  `EXPLAIN (ANALYZE, BUFFERS, WAL)` plan (`<run>.plans.json`). The record's
  `postgres_per_request` holds statement time, statements, buffers, WAL, WAL
  commit records, committed transactions and bytes each way per request.
  For FerroEHR, `statement_groups` splits the statements into the read, the
  gathered and held intakes, the frontier, the guarded commit, single-EHR
  AQL and population AQL, and `<run>.groups.json` keeps the whole plans of
  the composition read, the guarded commit and each single-EHR AQL
  statement. The plans come from the collector's files, because the
  container log interleaves and drops multi-line plans.
- `scripts/perf/cdr-benchmark.sh compare` runs one FerroEHR run and one
  EHRbase 2.40.0 run back to back. EHRbase runs on
  `docker/cdr-benchmark-ehrbase.yml`, its images pinned by digest from the
  FerroTASK mirror, under the same limits and the same warm-store steps. The
  subcommand writes `compare.json` and prints the per-request table and
  FerroEHR's statement groups. EHRbase is the comparison point, never an
  oracle.
- `scripts/perf/cdr-benchmark.sh targets <label> [<baseline-label>]` judges
  a compare run against `targets-6.0.0.json`, the v6.0.0 performance targets
  (#7559). It writes `<label>/targets.json`, prints one row per target, and
  exits 1 when a target is missed or not measured. Two rules are worth
  knowing:
  - A patient-view single-EHR statement is one with 1,000 calls or more in
    the run.
  - The access record's cost is counted per request, since a read writes
    about one entry.
- `scripts/perf/cdr-benchmark.sh campaign <version> [<baseline-version>]`
  runs the whole v6.0.0 campaign. On a quiet host (`CDR_BENCH_QUIET=1` unless
  set otherwise), it compares the release candidate's tag and published
  images with EHRbase, runs the baseline release candidate's FerroEHR arm for
  the throughput ratio, and then judges the targets.
- `scripts/perf/cdr-benchmark.sh capacity` runs the capacity harness of the
  same revision (`scripts/perf/capacity.sh`) with the ferrohealth-perf version
  `docs/VERSIONS.md` pins there; `scripts/perf/gate.sh` refuses any other
  binary. Steps past the knee are read from `CAPACITY_GENERATOR=network`, the
  driver's default, for the reason the section "Capacity past the knee"
  below records.

A pre-release campaign uses the harness of `main` at the time it runs, never
the harness of the record it is compared with. A figure measured with another
harness revision or another ferrohealth-perf version is not compared row by
row with this one. To compare, measure the earlier image again in the same
session with the current harness, as one more arm. When the earlier image
refuses the current harness's configuration (5.7.0 refuses the v6 keys of
the capacity harness), only cdr-benchmark compares the two, since it reaches
both servers over ITS-REST alone.

**Memory is compared on anon.** The container figure `podman stats` reports,
like the cgroup's `memory.current`, counts the page cache and the shared
buffers its backends touched, so it grows with the store and the files read
until the container's limit reclaims it. The record's `anon_max_bytes` is
the memory the processes hold themselves, and the release-to-release
comparison reads it (#7156). `shmem_max_bytes` and `file_max_bytes` are
recorded beside it.

## 6.0.0-rc4 beside 5.7.0, 2026-12-06

The pre-final benchmark of #6815. The figures per run are in `6.0.0-rc4.json`,
the capacity harness's summary in `capsum-6.0.0-rc4.md`, and the book's
performance page renders them (`scripts/render/release-benchmark.sh`).

### Set-up

- Servers `ghcr.io/ferrohealth/ferroehr:6.0.0-rc4` (`sha256:73d060cf…`) and
  `:5.7.0` (`sha256:44c9268c…`), arm64, each on the PostgreSQL image built from
  its own tag's `docker/postgres` (19.0 for rc4, 18.6 for 5.7.0).
- The same host and VM as the campaign below. Every other worker was paused,
  and each run started with the host at least 85% CPU idle over 2 s, no cargo
  or rustc process and no other container.
- cdr-benchmark v0.19.0 (`7a3405d`), built from its tag, with the warm-store
  method of the campaign below on each tag's own quickstart
  `docker-compose.yml`: local subject index, `[server.caller_rate]` removed,
  `database.max_connections` 20, the request log at `warn`. Runs: w16, three
  at 24 workers, one at 64.
- **The committer.** cdr-benchmark's FerroEHR preset states each
  contribution's committer as the placeholder `DV_IDENTIFIER{issuer:
  "ferroehr", id: <Basic user>}`. FerroEHR 6 accepts a placeholder only under
  its own Basic issuer (`[api] basic_issuer`, by default the system id), so
  rc4 runs with `basic_issuer = "ferroehr"`; without it every contribution is
  refused `403` and 1,959 of 2,020 jobs fail. The image of `ef9de89e6a` below
  refuses them the same way, so that campaign must have set it too, though
  its set-up does not say so. 5.7.0 accepts the placeholder unchanged. rc4
  also keeps the connection budget of 70, a key 5.7.0 does not have.
- The capacity harness at `ef9de89e6a` (ferrohealth-perf 0.15.0, the harness
  of the campaign below, for comparability), docker topology, the default
  `mix`, 20,000 patients, 15 s warm-up and 60 s measured, two runs a step,
  each restored from the snapshot. It cannot measure 5.7.0: that server
  refuses the harness's v6 configuration (`[auth.issuer]`, `[authz.grants]`),
  and 5.7.0 ships no harness of its own.

### Findings

- **Throughput:** at 24 workers rc4 answers 3,071 to 3,182 op/s, 5.7.0 2,882
  to 2,968 (+5.8% on the medians); at 64 workers 3,377 against 2,930.
- **Writes are faster, reads slower.** Against 5.7.0 at 24 workers, the
  composition, contribution and EHR writes fall 27 to 54% at p50 and up to
  45% at p99. Every read's p99 rises 65 to 204% (GET composition 11.4 to
  21.8 ms), and EHR_STATUS, EHR, contribution, directory and definition reads
  rise 24 to 64% at p50 too. Running rc4 with the database connection
  unencrypted gave the same composition read p99 (21.8 and 25.0 ms), so TLS is
  not its cause.
- **Memory:** the server's peak is about the same (670 to 728 MB against 533
  to 768); PostgreSQL's container peaks at 2,425 to 2,598 MB against 1,596 to
  1,675. That figure counts the page cache; the section below splits it.
- **Capacity:** 1,000 and 2,000 rps answered in full with no failure (the
  campaign below failed 82 requests at 2,000). Past the knee rc4 answers
  2,289 rps at 3,000 (below: 1,882), 2,170 at 4,000 and 1,866 at 5,000, every
  failure a `503`. That is 94.8% and 81.5% of the 3,000 figure, under the 95%
  #6325 asks. PostgreSQL CPU per request falls from 1.92 to 1.96 ms to 1.44 to
  1.48 below the knee; past it, PostgreSQL drops from 4.6 to 3.9 cores while
  the VM kernel's load reaches 31 to 35 on 8 cores.

### PostgreSQL memory: anon, shared buffers and page cache (#7156)

Three sessions on the same host, 2026-12-07, ran
`scripts/perf/cdr-benchmark.sh arm` on rc4 and 5.7.0 in turn, 24 workers,
five runs per release. Other workers were running (1-minute load 4.9 to 9.3
on 18 cores), so only the comparison inside the sessions counts. Both
quickstarts run PostgreSQL with `shared_buffers` 1GB, `work_mem` 16MB and
`max_connections` 100 in a 4 GiB container; rc4's is 19.0 with TLS, 5.7.0's
18.6 without.

| PostgreSQL container | 5.7.0 | 6.0.0-rc4 |
|---|---:|---:|
| anon max, MiB | 401 to 441 | 959 to 1,145 |
| shmem max, MiB (the shared buffers touched) | 1,085 to 1,091 | 1,086 to 1,088 |
| file max, MiB (page cache) | 3,267 to 3,356 | 3,013 to 3,058 |
| `memory.peak`, MiB | 3,781 to 3,901 | 4,096 (the limit) |
| client backends | 43 to 44 | 65 to 66 |
| RssAnon over all processes, MiB | 458 to 507 | 1,051 to 1,106 |

The shared buffers are the same size in both, and the page cache takes
what is left of each container, up to rc4's 4 GiB limit. The rise is
anonymous memory, about 600 to 700 MiB, in two parts:

- **22 more backends.** rc4 opens every connection of its three pools before
  it answers ready (#5774), 65 at this campaign's pool of 20 and budget of 70.
  5.7.0 keeps two idle per pool and reached 44 under this load.
- **Larger plan caches per backend.** A backend's memory contexts total 6.7
  MiB on rc4 against 4.7 on 5.7.0 (`pg_log_backend_memory_contexts`, 57 and
  44 backends). The catalog cache is the same (CacheMemoryContext 1.7 against
  1.6 MiB a backend). The cached plans are not: CachedPlan, CachedPlanQuery
  and CachedPlanSource hold 2.5 MiB a backend against 0.8. rc4 keeps 356
  prepared statements per connection where 5.7.0 kept sqlx's default of 100
  (#5884) and settles its gate reads on generic plans (#6392).

The PostgreSQL major is not separated: neither server starts on the other
release's PostgreSQL image.

### Capacity past the knee: the generator's path (#7155)

The drop past the knee is the cost of the host's port forwarder. One session
on the same host ran the same rc4 image and seeded snapshot twice per rate,
once with the generator on the host and once with `CAPACITY_GENERATOR=network`,
the generator in a container on the servers' network with no forwarder
between. Other workers were running, so the host was not quiet (1-minute
load 8.6 to 17.7 on 18 cores at the steps), and only the comparison inside
the session counts. The harness's summary is `capsum-6.0.0-rc4-generators.md`.

| offered rps | answered, generator on the host | answered, generator on the network |
|---:|---|---|
| 3,000 | 2,365 | 2,700 |
| 4,000 | 2,118 (89.6%) | 2,694 (99.8%) |
| 5,000 | 1,883 (79.6%) | 2,672 (99.0%) |

With the generator on the host, the share past the knee falls as it did in
the campaign above. With the generator on the network, the mix answers at
least 95% of its 3,000 figure at 4,000 and 5,000. The server's own CPU is
1.5 cores in every step. The criterion that the mix holds its throughput
past the knee is therefore read from steps run with
`CAPACITY_GENERATOR=network` on this host.

## main `ef9de89e6a`, 2026-11-26

### Set-up

- Server `ghcr.io/ferrohealth/ferroehr@sha256:44fa8865…` (arm64, revision
  `ef9de89e6a`), PostgreSQL 19.0 `ghcr.io/ferrohealth/ferroehr-postgres@sha256:2fc22cc0…`,
  data checksums on.
- One 8-vCPU 16 GiB Podman VM (`libkrun`) on an 18-core Apple silicon host;
  the generators run on the host.
- cdr-benchmark v0.19.0 (`7a3405d`, openehr-sdk-go v0.51.0), the default
  workload. The quickstart `docker-compose.yml` of `ef9de89e6a` with the local
  subject index, `[server.caller_rate]` removed (the benchmark's "rate limiter
  off"), the database published, `database.max_connections` 20, connection
  budget 70 and the request log at `warn`. Each run is the warm-store method:
  a fresh store, an unmeasured warm-up (`--ehrs 100 --seed 1`), `ANALYZE` and
  `CHECKPOINT`, then the measured run (`--ehrs 200 --seed 17112026`, 150,636
  requests).
- The capacity harness (`scripts/perf/capacity.sh`, ferrohealth-perf 0.15.0),
  docker topology, the default `mix`, 20,000 patients under care, open loop,
  15 s warm-up and 60 s measured, two runs a step, each restored from the
  seeded snapshot.
- Each run started once the host was at least 85% CPU idle over 2 s with no
  cargo or rustc process and no other container; the host's 1-minute load at
  each start is in the tables (other agents' processes count in it).
- Per-run figures: `ef9de89e6a.jsonl` (cdr-benchmark) and `capsum-raw.md`
  (capacity harness).

### cdr-benchmark v0.19.0

Operations are 2xx job-run requests per second. Latencies in ms (p99 is
count-weighted over a group's rows). CPU from the containers' cgroups; "VM"
is the whole VM's busy CPU. Waits are PostgreSQL client backends sampled at
10 Hz, as mean backends per state.

| run | workers | ops/s | validity | GET composition p50 / p99 | POST composition p99 | CONTRIBUTION p99 | server / PG CPU-ms per op | VM cores | VM CPU-ms per op | commits / statements per op | WAL B per op | PG wire B per op | waits: CPU / WALWrite / WalSync | clinical pool acquires > 1 ms | anon MB server / PG | host load at start |
|---|---:|---:|---|---|---:|---:|---|---:|---:|---|---:|---:|---|---:|---|---:|
| step.w4 | 4 | 1,438 | ok | 1.98 / 3.82 | 7.18 | 9.33 | 0.558 / 1.075 | 3.62 | 2.52 | 2.75 / 3.03 | 8,310 | 21,520 | 1.27 / 0.11 / 0.44 | 0.0% | 406 / 807 | 3.58 |
| step.w8 | 8 | 2,091 | ok | 2.78 / 6.02 | 10.61 | 12.65 | 0.586 / 1.069 | 4.91 | 2.35 | 2.57 / 2.86 | 8,215 | 21,109 | 1.78 / 0.59 / 0.66 | 0.0% | 404 / 828 | 5.46 |
| step.w16 | 16 | 3,025 | ok | 3.82 / 9.05 | 14.57 | 19.05 | 0.560 / 0.906 | 5.95 | 1.97 | 2.34 / 2.64 | 8,149 | 20,646 | 2.51 / 1.50 / 0.76 | 0.0% | 462 / 810 | 4.92 |
| step.w32 | 32 | 3,499 | ok | 6.97 / 17.45 | 22.94 | 30.61 | 0.528 / 0.894 | 6.49 | 1.85 | 2.19 / 2.48 | 8,112 | 20,331 | 3.48 / 2.85 / 0.71 | 6.9% | 461 / 871 | 5.49 |
| ref24.r1 | 24 | 3,297 | ok | 5.43 / 12.95 | 18.43 | 24.90 | 0.567 / 0.921 | 6.39 | 1.94 | 2.23 / 2.53 | 8,130 | 20,411 | 3.24 / 2.03 / 0.75 | 0.1% | 556 / 814 | 6.23 |
| ref24.r2 | 24 | 3,508 | ok | 5.13 / 12.71 | 17.82 | 22.32 | 0.529 / 0.853 | 6.35 | 1.81 | 2.21 / 2.53 | 8,066 | 20,271 | 3.12 / 2.08 / 0.74 | 0.1% | 464 / 809 | 5.21 |
| ref24.r3 | 24 | 3,479 | ok | 5.16 / 12.35 | 17.11 | 23.12 | 0.523 / 0.872 | 6.35 | 1.83 | 2.24 / 2.53 | 8,175 | 20,406 | 3.19 / 2.20 / 0.76 | 0.1% | 497 / 834 | 4.43 |
| ref64.r1 | 64 | 3,792 | ok | 14.08 / 29.98 | 35.38 | 48.89 | 0.512 / 0.875 | 6.76 | 1.78 | 2.12 / 2.42 | 7,822 | 19,711 | 4.19 / 3.19 / 0.73 | 94.6% | 502 / 886 | 6.02 |
| ref64.r2 | 64 | 3,479 | ok | 15.30 / 34.02 | 40.71 | 56.33 | 0.578 / 0.924 | 6.49 | 1.87 | 2.14 / 2.43 | 7,993 | 19,173 | 4.03 / 2.94 / 0.75 | 95.1% | 545 / 864 | 6.33 |
| ref64.r3 | 64 | 3,793 | ok | 14.11 / 29.15 | 34.33 | 47.01 | 0.515 / 0.879 | 6.74 | 1.78 | 2.12 / 2.42 | 7,898 | 19,540 | 3.85 / 3.15 / 0.70 | 94.6% | 566 / 849 | 7.42 |
| ref128.r1 | 128 | 3,815 | ok | 16.16 / 37.40 | 41.79 | 57.76 | 0.501 / 0.858 | 6.66 | 1.75 | 2.12 / 2.41 | 7,850 | 19,618 | 4.07 / 3.34 / 0.69 | 96.7% | 503 / 865 | 5.69 |

The benchmark's own `op/s` line reads 3,344 to 3,558 at 24 workers and 3,529
to 3,870 at 64 to 128.

- **The limit:** from 32 workers the VM is 6.5 to 6.8 of 8 cores busy and 2.9
  to 3.3 backends wait in `LWLock:WALWrite`; the clinical pool of 20 queues
  behind them (95% of acquires over 1 ms at 64 workers).
- **Against 8,000 operations a second on 8 vCPU** (about 1.0 VM CPU-ms an
  operation): 1.75 to 1.94 today, so the work per operation has to fall
  about 1.8 to 1.9 times.
- `cdr-benchmark compare` against the previous campaign's `ref24.r1`
  (`32fe431bd1`): composition reads p95 −23 to −27%, template examples
  −25%, deletes −26%.

### Capacity harness, mix

Per request: CPU from the containers' cgroups, "VM" the whole VM's busy CPU.

| offered rps | answered (run 1 / run 2) | failed (run 1 / run 2) | server / PG CPU-ms per req | VM CPU-ms per req | transactions per req | host load at start |
|---:|---|---|---|---:|---:|---|
| 1,000 | 1,000 / 1,000 | 0 / 0 | 0.93 / 1.96 | 4.51 | 2.97 | 4.61 / 7.99 |
| 2,000 | 1,998 / 2,000 | 82 / 0 | 0.79 / 1.94 | 3.74 | 2.41 | 6.92 / 6.76 |
| 3,000 | 1,819 / 1,944 | 84,954 / 76,910 | 0.84 / 1.93 | 4.10 | 2.30 | 9.23 / 9.35 |
| 4,000 | 1,901 / 1,781 | 155,378 / 163,551 | 0.89 / 1.92 | 4.34 | 2.29 | 8.53 / 11.51 |
| 5,000 | 1,719 / 1,694 | 244,760 / 246,354 | 0.98 / 1.96 | 4.74 | 2.28 | 10.93 / 9.54 |

- **#6325's criterion 4:** at 4,000 rps the harness answers 97.8% of what it
  answers at 3,000 (1,841 against 1,882); at 5,000, 90.7% (1,707).
- **PostgreSQL CPU per request is 1.92 to 1.96 ms**, where the campaign at
  `3d619d49bf` measured 1.12 to 1.37. The statements behind it are on #6635:
  the facts check `party.facts_behind` takes 171 to 202 buffers a call and
  0.53 to 0.93 ms, on every request of the care posture.
