# CI and CD

FerroEHR's pipeline runs in four tiers. Only the first two can block a merge,
and they block it through one required check, `conclusion` in
`.github/workflows/ci.yml`. No specification governs the tier split: it is
our own design, recorded here (owner decisions D-4 and D-5, 2026-11-24).

## A required check is exact

A check that `conclusion` needs counts something a runner cannot vary:
pass or fail of a test, SQL statements, WAL bytes, allocations, callgrind
instructions, wire bytes, a diff. A check that reads a clock (thread CPU,
wall time, latency, throughput) never blocks a merge. Hosted runners are
shared VMs
(<https://docs.github.com/en/actions/reference/runners/github-hosted-runners>),
so a clock reading on one is noise the merge queue must not carry. Such a
check runs in the nightly tier against the same thresholds; moving it there
changes no threshold, corpus or test.

## The tiers

| Tier | Runs on | What | Blocks a merge |
|---|---|---|---|
| Gate | `pull_request` | change detection, fmt, lint and guards, clippy, the test build and its shards, rustdoc, codegen drift, cargo-deny, the exact budgets, conformance, the deployment harness, chart boot, and the quickstart as the book shows it when a file, a page or a script it follows changed (`quickstart-smoke`), with the restore and the installation for real data as the book shows them (`restore-by-the-book`) | yes, through `conclusion` |
| Queue | `merge_group` | change detection, fmt, lint and guards, cargo-deny, clippy and the slim server feature combos, the bin link, the smoke set (every library and bin test target and the server's wiring tests), and, when the viewer changed, its lint, format, types and unit tests, its Rust tests and its screens in Playwright with axe | yes, through `conclusion` |
| Pull request | `pull_request` | the guards that read pull-request context (changelog, crate and chart versions, migrations, screenshots, privacy boundary), the browser lanes when the viewer changed, the documentation site build with its lint and internal link check when a site input changed (`docs-build.yml`), CodeQL when Rust or workflow paths changed | yes for the guards, the browser lanes and the site build; CodeQL is advisory |
| Main | `push` to `main` | the caches pull requests read, the docs build and deploy (`docs.yml`), the images, coverage with SonarQube Cloud | no |
| Nightly | `schedule` on `main`, `workflow_dispatch`, the `ci:perf` and `ci:heavy` labels | every `ci.yml` lane with the browser lanes in full, perf A/B, the CPU budget, the feature-combination and MSRV sweeps, fuzzing, CodeQL's baseline | no |

The pull request runs the full gate on its own tree, so a merge group runs the light queue set (owner ruling 2026-11-25): it proves the merged tree builds and passes its smoke set, and the nightly full run checks `main`. Clippy and the slim server feature combos run in the queue again (owner decision 2026-12-09, #7350): two pull requests that each pass clippy alone can fail it together, and on 2026-12-08 one such pair put a `needless_borrow` on `main` that failed every open pull request's clippy lane until #7301. Both lanes run beside the test archive build and finish before it. The viewer UI lane (`test-viewer-ui`) runs in the queue too (#7938): no other queue lane reads the viewer's TypeScript, and on 2026-12-21 two unformatted viewer files reached `main` through one, so a minute of `npm` checks guards every merged tree. The viewer's Rust tests and screens (`test-viewer`) run in the queue as well (#8016): a screen test reads the fixtures and the text another page's change may move, and on 2026-12-22 a journey of #7980 and a fixture of #8011, each green alone, landed one after the other and failed together. The job takes 9 to 12 minutes beside the test archive and its smoke set, which take about 15. `npm audit` stays on the pull request, since an advisory published in between says nothing about the merged tree. The merge queue checks the exact tree that lands
(<https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue>),
so a push to `main` whose tree a merge-group run passed re-runs nothing: the
`changes` job finds that run (`scripts/lib/queue-runs.sh`), and each cache
lane only builds. A push no merge-group run passed runs every lane.

## Which packages a change builds

`scripts/lib/affected.sh` maps the changed paths to workspace packages
through the `cargo metadata` graph
(<https://doc.rust-lang.org/cargo/commands/cargo-metadata.html>), and
clippy, the test build and its shards, and rustdoc run for those packages
alone. A path under a member reaches that member; any other path reaches the
members whose Rust sources name that path, or a directory above it, in a
string literal, so a book page reaches only the tests that read it; a
reached package reaches its dependants, transitively, and their
dev-dependants. The toolchain, `.cargo/`, `.config/`, the lint, format and
cargo-deny configurations, anything under `.github/` or `scripts/lib/`, an
orphan under `app/`, `crates/` or `tools/`, and a third-party line of
`Cargo.toml` or `Cargo.lock` reach every package, and then every lane runs.

The lanes follow the packages (#7929). The test build and its shards, the
bin link, the slim feature combos, codegen drift, the server binary and the
deploy probes run when a package other than the viewer is reached; the
viewer's build and browser lanes when the viewer is; the callgrind count and
the release nesting limit when `openehr-its` is. The lanes that read no
Rust package (the chart, the images, the VEX documents, the site) take
their paths from `scripts/lib/change-lanes.sh`. A viewer-only change runs
the viewer's lanes and the whole-tree checks (rustfmt, lint and guards,
cargo-deny, cargo-machete), and no PostgreSQL shard. `conclusion` passes a
lane that detection skipped and fails one that failed or was cancelled.

The deploy-probe job also runs the hosted sandbox's seed
(`scripts/sandbox/seed-check.sh`): `scripts/sandbox/reseed.sh`, whole, on the
stack of `deploy/hosted/` with the image of the pull request. It runs with the
probes, and for a change under `scripts/sandbox/`. The nightly reseed of the box
(`sandbox-reseed.yml`) does not use it.

A pull request measures its own change. A merge group measures the whole
group, from where it forked from the base branch to its head: a group's
`base_sha` is the head of the entry ahead of it, and GitHub merges every
entry of a group once its last entry passes (#5741). A push, a schedule and
a base that cannot be resolved build every package, and the nightly full run
is the backstop for a read the literal scan cannot see.

## The analyzers

Owner decision of 2026-11-25: "Sonar off PRs, CodeQL kept". SonarQube Cloud
with its coverage run analyses `main` on each push and weekly. An analysis in
progress always finishes, and a newer push waits behind it, replacing any
push already waiting (`sonar.yml`, #6574, #6784). CodeQL runs on every
pull request that touches Rust sources, Cargo files, workflows or actions,
and daily on `main` (`codeql.yml`): the actions analysis on each of those
pull requests, so code scanning finds every configuration `main` carries
(#6783), and the rust analysis when Rust inputs changed. Both are advisory
(`.claude/rules/ai-code-review.md`).

## The nightly tier

- **`ci.yml`:** every lane, as if the change touched everything, the browser
  lanes in full included.
- **`nightly.yml`:** perf A/B (`scripts/perf/gate.sh ab`) against the commit
  the previous night measured, the hot-path CPU budget on optimised code, the
  clippy feature-combination sweeps (the slim server, `openehr-its` and
  `openehr-sdt` on wasm32, the ITS-REST features), the viewer's edit form
  over every field of the CKM templates and the MSRV check with
  cargo-hack
  (<https://doc.rust-lang.org/cargo/guide/continuous-integration.html#verifying-rust-version>).
- **`fuzz.yml`:** each fuzz target for its time budget.
- **`codeql.yml`:** both languages on `main`, daily.

The timing lanes judge for a stable signal with no threshold changed:
perf A/B runs eight load-phase pairs, so a metric breaches in most pairs or
not at all and one low base sample cannot carry a breach (#6458), and the
CPU budget runs three rounds on three runners, each recording its CPU
model, since a path's share moves with the model (#6477, #7215).
`scripts/perf/cpu-verdict.sh` leaves a round unjudged when it ran on a
model `scripts/perf/cpu-budget-models.txt` does not list (while the list is
empty it judges every model) or when the test refused it as too noisy
(#6569), and fails when a path's median share over the judged rounds is
above its ceiling and at least two judged rounds are above it. One runner
can be slow on every path while the reference loop does not move, so a
single round never carries a breach alone, and a night with one judged
round says so (#7413). Ceilings are set from the shares of judged models only;
the list holds the AMD EPYC 7763, the model whose rounds keep them (#7309),
and a night whose rounds all ran on other models judges nothing and says so.

A pull request runs the nightly timing lanes when it carries `ci:perf`, and
every lane of `nightly.yml` when it carries `ci:heavy`. Adding the label
starts the run. None of these runs is in `conclusion`.

`nightly-report.yml` reads every scheduled run of CI, Nightly, SonarQube
Cloud, Fuzz and the Performance guard on `main`. A red one files one issue for
its workflow, or comments on the open one, with the failed jobs and the commits
since that workflow's previous scheduled run. The Performance guard dispatched
on another branch builds and measures that branch's image.

## Concurrency

Groups follow GitHub's documented rules
(<https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#concurrency>):

- a pull request's runs share its ref, and a newer push cancels the older run;
- each merge-group entry has a group of its own commit, which only the queue
  cancels;
- push runs of `ci.yml` share one group, and a newer push cancels the older
  run; `docs.yml` and `containers.yml` let a newer pending run replace an
  older one but never cancel a running one, since a container build stopped
  between its digest push and its tags leaves GHCR orphans (#3731);
- scheduled runs never cancel each other.

## Build settings and the compile cache

Every CI workflow that compiles for tests sets `CARGO_INCREMENTAL=0`,
`CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`
(<https://doc.rust-lang.org/cargo/reference/environment-variables.html>):
CI compiles from a cache, never incrementally, and debug info is link weight
no cache removes. No workflow limits `CARGO_BUILD_JOBS`.

The build jobs (`build`, `build-tests`, `test-viewer`, `codegen-drift`,
`instructions`, `nesting-release` and the nightly CPU budget) compile through
sccache on an S3-compatible bucket once one exists
(<https://github.com/mozilla/sccache/blob/main/docs/S3.md>), through
`.github/actions/sccache`. Until then the action does nothing and rust-cache
keeps the compiled crates as before. To switch it on, an owner sets, at the
organisation or the repository:

| Kind | Name | Value |
|---|---|---|
| variable | `SCCACHE_BUCKET` | the bucket's name |
| variable | `SCCACHE_ENDPOINT` | `https://<account id>.r2.cloudflarestorage.com` for Cloudflare R2 |
| secret | `SCCACHE_RW_ACCESS_KEY_ID`, `SCCACHE_RW_SECRET_ACCESS_KEY` | an R2 API token with object read and write on the bucket |
| secret | `SCCACHE_RO_ACCESS_KEY_ID`, `SCCACHE_RO_SECRET_ACCESS_KEY` | an R2 API token with object read only |

The region is `auto`, as R2 requires, and every entry sits under the key
prefix `ferroehr/`. A pull request reads with the read-only token and
`SCCACHE_S3_RW_MODE=READ_ONLY`, so it never writes an entry `main` or the
merge queue reads; the merge queue, `main` and the nightly write. With the
bucket set, rust-cache keeps only the registry and the tools of those jobs.
The lanes that publish restore no build cache: the image builds of `containers.yml`
and `release.yml`, the archives, the chart and the crates each compile and
package what they publish from the checked-out commit, the lockfile and the
registry (SLSA v1.2, Build track, isolated builds).

## The CI PostgreSQL image

The database jobs (the test shards, the merge group's smoke set, the CPU
budget, the coverage run and the stress lane) run
`ghcr.io/ferrohealth/ferroehr-ci-postgres`, pinned by digest in
`docker/ci-postgres/image.ref`. Its recipe, `docker/ci-postgres/Dockerfile`,
builds on `docker/postgres`'s base digest and starts PostgreSQL with the
non-durable settings (<https://www.postgresql.org/docs/current/non-durability.html>),
`pg_stat_statements` preloaded and 400 connections, because a service
container takes no command
(<https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#jobsjob_idservices>).
`ci-postgres.yml` builds it on a pull request that changes it and pushes it
on `main`, printing the digest; a change that moves the base updates
`image.ref` to that digest in the next pull request. It is a test image and
never ships.

The `test (pg18)` shards run the same archive on PostgreSQL 18, the oldest
release FerroEHR supports (#7435). They start the upstream
`postgres:18.7` image by its index digest as plain containers, with the CI
image's settings on the command line, so no image is built for them. Budgets
gate on PostgreSQL 19 alone, a rule of the FerroHEALTH family and its own
design, as no specification governs it: on 18 the functional suite gates
fully, and the budget cases (the statement, round-trip and WAL budgets, every
count read from `pg_stat_statements`, and the buffer ceilings measured on 19)
run after it in a step that writes their figures to the job summary and never
fails the job. The step names each path that got worse on 18: 18 has figures of its own
where it runs more statements than 19, each with its cause
(`app/ferroehr-rest/tests/it/statement_budget/on_18.rs`), and the limits
measured on 19 hold for everything else.
