---
paths: ["crates/**"]
---

# Published crates discipline (crates.io)

The eleven `crates/*` spec crates are **published on crates.io** (issue #1886;
policy in `docs/VERSIONS.md` §Product and crate versioning, procedure in
`.claude/rules/changelog.md` §Publishing the openehr-* crates). Published
versions are immutable, so version hygiene is a hard rule. The version is
planned at release and written into the tree by the release pull request
alone (#4555, #7091): two open pull requests that both took "the next
version" rewrote the same lines in nine manifests and two lockfiles, and the
second always conflicted. The tree carries the version crates.io publishes,
so the root `[patch.crates-io]` entries resolve a family crate that requires
the published line (FerroAUDIT's `ehds-logging`, `ihe-atna`) to these
crates, and the graph holds one openEHR model.

## The authority: Cargo SemVer, judged by cargo-semver-checks

The versioning rule is The Cargo Book, "SemVer Compatibility"
(<https://doc.rust-lang.org/cargo/reference/semver.html>), and nothing of
our own beside it: a `0.y.z` release "can treat changes in "y" as a major
release, and "z" as a minor release", and "0.0.z releases are always major
changes". The judge is `cargo-semver-checks`
(<https://github.com/obi1kenobi/cargo-semver-checks>, pinned in
`docs/VERSIONS.md`), run by `scripts/checks/semver.sh` (#5353), with
`cargo-public-api` (<https://github.com/cargo-public-api/cargo-public-api>,
pinned there too) beside it. The cargo-semver-checks README (v0.51.0) lists "breaking type
changes, for example in the type of a field or function parameter" among
what it does not catch, and #6995 shipped one as `openehr-query` 0.6.1. So
`semver.sh` also diffs each crate's public items, every feature on, against
the same release, and counts any item removed or changed as a break (#6998):

- **On every pull request and in the merge queue** that reaches `crates/`,
  a manifest, the lock or the toolchain, the `crate-semver` CI job runs
  `semver.sh report`: each of the eleven against its newest release on
  crates.io (main can carry a planned version not yet published, so
  crates.io is the baseline), on the judge's default feature set and on
  `--only-explicit-features`. It names the release the change needs and
  refuses nothing the stamp can still answer; it fails only when it cannot
  judge a crate.
- **In the publish plan**, `publish-crates.sh plan` takes the version from
  `semver.sh next`: the next patch for a compatible change, the next minor at
  patch 0 for a break, lockstep over the eleven.
- **In the release plan**, `scripts/release/plan.sh` runs `semver.sh check`
  over the version the crates leg stamps, before any upload, and refuses a
  break that version does not answer.
- **A public dependency moved to another compatibility line is a break**
  (`scripts/lib/public-deps.sh`: a `ferrohealth-*`, `ferrobridge-*`,
  `fhir-types`, `fhir-search` or `hl7v2-types` requirement whose caret line
  moved since the release). The chapter has no entry for it; its intro counts
  as breaking the "changes that will cause cargo and rustc to fail to build
  something that previously worked", and the public-item diff sees no
  dependency's own API.
- **The line leaves `0.0.z` at the next publish** (owner decision
  2026-11-10, #5353): `semver.sh next` turns the newest `0.0.z` into
  `0.1.0`, so on `0.1.z` an additive change ships as a patch and only a real
  break moves every consumer.

## The version rule

- **A pull request never edits the lockstep version**, the release pull
  request excepted (below). It changes crate
  content freely and leaves every crate's `version` and every internal
  `path = "../openehr-*", version = "…"` requirement as they are, and so
  leaves both lockfiles' `openehr-*` entries alone. A requirement it adds
  between members (a new dependency) states the lockstep version the
  manifests already carry, and one it drops goes with its dependency.
  `scripts/checks/crate-version-guard.sh <base> <head>` refuses a change that
  moves either; the `crate-version-guard` CI job runs it on every pull
  request and the push hook runs it locally (`--self-test` proves it). It
  also reports whether packaged content changed, which needs nothing from
  the author: the publish turns it into a new version.
- **Packaged content** is what the crate's `include` list ships: `src/**`,
  `assets/**` (term), the embedded ITS-JSON schema (its), `README.md`, the
  `LICENSE-*` texts, and `Cargo.toml` itself, plus a root
  `[workspace.dependencies]` or `[workspace.package]` entry a member inherits
  with `workspace = true`, because `cargo package` renders the concrete value
  (#3036; an MSRV move is one). Tests, fixtures, vendored codegen inputs, and
  `CLAUDE.md` are not packaged.
- **The release pull request bumps, once per release.** `scripts/release/publish-crates.sh
  plan` reads the newest version crates.io holds of the eleven, downloads
  `openehr-base`'s archive of it (checked against the index checksum), and
  reads the commit it was packaged from out of the `.cargo_vcs_info.json`
  cargo writes into every package. When packaged content is unchanged since
  that commit (`crate-version-guard.sh changed <sha> HEAD`), the version stays
  and the publish is a no-op; otherwise it is the version `semver.sh next`
  derives from it, never below the manifests' own version. On the
  `release/vX.Y.Z` branch, `publish-crates.sh stamp <version>` writes it
  into the eleven manifests, every internal requirement, `Cargo.lock` and
  `fuzz/Cargo.lock`, and the release pull request commits it with the
  `no-crate-bump` label. A real release's plan and the real publish of
  `publish-crates.yml` run `publish-crates.sh in-step`, which refuses when
  the planned version differs from the tree's, so the version on crates.io
  is always the one `main` states. A change merged after the stamp that
  moves the plan (a break where the stamp answered a patch) refuses the tag
  until the release branch stamps again.
- **Changed content is never published under an existing version.** Before
  any upload, `publish-crates.sh publish` checks every crate that already
  holds the stamped version: the commit its archive was packaged from must
  have the same packaged content as `HEAD`, or the publish is refused. An
  archive that records no commit, or one this history does not hold, is
  refused too, because its content cannot be compared.
- **Bumps are lockstep across all eleven**: the internal `version =`
  requirements move with the set, and the version answers the largest change
  the judge finds in any of the eleven. The stamp refuses a tree whose eleven manifests
  disagree.
- **A crate new to the tree** joins the lockstep set at the manifests'
  version and the `CRATES` list of `publish-crates.sh` in the pull request
  that adds it. `semver.sh` has no release to judge it against until its
  first upload, which is manual: crates.io configures a Trusted Publisher
  only for a crate that exists.
- Escape hatch: the `no-crate-bump` PR label, ONLY for the release pull
  request that stamps the version and for a crate's first, manual release.
- **A break leaves the family behind until it follows.** The patch applies
  only while the tree's version matches a family crate's requirement (The
  Cargo Book, "Overriding Dependencies"): once a break stamps `0.9.0`, a
  family crate on `^0.8` pulls the crates.io `0.8` copy again until it moves
  to the new line.
- Gaps in the published sequence are normal: a crate published on its own
  takes a number the set then skips.

## Version identity

- The package version is the crate's **own independent SemVer line** — it
  says nothing about the implemented spec, and it NEVER adopts a spec
  version (owner correction 2026-08-04: tying the package to the spec
  version would freeze the crates' ability to keep improving while the
  vendored spec stands still). The spec pin is PER GENERATION (owner ruling
  2026-08-05, #1942): the generated crates carry the emitted `Generation`
  enum ONLY (derived `Default` marking the current generation, per-variant
  `const fn spec_version()`, from the composition table) — no version
  constant exists in them at any level (a constant is a second copy of the
  enum's fact and can only drift); the hand-written single-spec crates keep
  a literal crate-level `SPEC_VERSION`. None of these move with the package
  version.
- A spec-pin bump (new vendored generation) changes the composition table
  + regeneration (the `Generation` enum follows); the package still just
  takes its next ordinary SemVer step.
- Graduating the line past `0.x` (declaring API stability) is an owner
  decision that re-opens the C-STABLE adjudication
  (`.claude/rules/reliability.md`) — the version chosen then is still ours,
  never a spec number.

## The publish lane is per crate, resumable, and verified

Both lanes publish the eleven members **one at a time in dependency order**
(`openehr-base`, `openehr-lang`, `openehr-term`, `openehr-rm`, `openehr-am`,
`openehr-cds`, `openehr-proc`, `openehr-query`, `openehr-its`, `openehr-sdt`, `openehr-adl`), treat "already exists on crates.io index" as done once the content is proven the same, and read the registry back
before reporting success. That is one implementation,
`scripts/release/publish-crates.sh` (`plan` / `stamp` / `publish` / `verify`), called
from an inline step in each lane — never a reusable workflow, because the OIDC
`workflow_ref` claim names the CALLING workflow, so sharing the job would
present the same identity while hiding which workflow file each Trusted
Publisher entry has to name.

It is deliberately not `cargo publish --workspace` for the real upload.
That command is all-or-nothing at the START — it refuses the whole run if any
member version already exists — while being non-atomic at the END, so a
partial publish cannot be finished by re-running it. Issue #2211 is the live
proof: six crates reached `0.0.15`, `openehr-its` and `openehr-adl` stayed at
`0.0.10`, and the retry was refused. Under lockstep `0.0.x`, where cargo
treats every `0.0.x` as its own compatibility set, that is a broken
dependency graph for every consumer rather than a cosmetic lag — which is why
the lane now fails when the published set is incomplete instead of exiting on
cargo's status.

`cargo publish --workspace --dry-run` remains the right whole-workspace
check: nothing is uploaded, so the all-or-nothing behaviour costs nothing and
every member is verified together.

## Packaging hygiene

- A new runtime-embedded asset (`include_str!`/`include_bytes!`) MUST be
  added to that crate's `include` list in the same PR — a missing entry
  builds locally and fails only at `cargo package`. Verify with
  `cargo publish --workspace --dry-run --locked`.
- New vendored/embedded material changes the license adjudication: openEHR
  machine-readable artifacts are Apache-2.0, so a crate that first embeds
  the crate keeps `Apache-2.0` in its `license` expression (nine crates are
  `Apache-2.0`: the seven generated model crates plus `openehr-its`, whose
  hand-written runtimes, entry points and wire-validation dispatcher ship
  with the generated code they carry, and `openehr-query` from 0.0.116, #4405;
  the two hand-written engines `openehr-adl` and `openehr-sdt` are `BUSL-1.1`
  — owner decisions 2026-09-03, 2026-09-04 and 2026-09-24, #3482; each BUSL crate
  ships its own `LICENSE` naming the crate as the Licensed Work) and ships
  `LICENSE-APACHE-2.0`.
- No Apache-2.0 crate takes a normal or build dependency on a BUSL-1.1 crate
  (dev-dependencies are exempt); `scripts/checks/licence-boundary.sh` in the
  `licensing` CI job refuses a crossing and a `license` that changes side.
- Internal dev-dependencies stay **path-only** (no `version =`) — cargo
  strips them at packaging, which is what keeps the dev-only dependency
  cycles (`openehr-rm` ⇢ `openehr-its`, `openehr-sdt` ⇢ `openehr-adl`)
  publishable. Never add a version to a dev-dependency on a sibling crate.
- Each crate's `README.md` is part of the published package and its
  crates.io front page — keep it accurate in the same PR that changes what
  it describes.

## Publishing

- **The release cut publishes the crates.** `release.yml` carries a `crates`
  leg after the GitHub release is published: real releases only, a leaf, and
  gated on the `crates-io` environment's required reviewer, so the pipeline
  pauses for an explicit approval before anything reaches crates.io (owner
  ruling 2026-08-27, issue #2836 — the dispatch-only arrangement let v4.0.6
  ship with the eight crates stepped and unpublished). A cycle that changed no
  packaged crate content approves through as a no-op.
- **`publish-crates.yml` is the between-releases lane**: the dry run (its
  default) and the recovery path when a release's leg fails — re-running it
  finishes a split set, because "already exists" counts as done.
- **Trusted Publishing matches the top-level workflow FILENAME**, so each of
  the eleven crates carries two publisher entries on crates.io, one naming
  `release.yml` and one naming `publish-crates.yml`, both under repository
  `FerroHEALTH/FerroEHR` and environment `crates-io`. A missing entry is
  refused at the token exchange. Adding the entries and the environment
  reviewer are owner clicks.
- The full procedure, including the manual first-release exception, lives in
  `.claude/rules/changelog.md` §Publishing the openehr-* crates.
