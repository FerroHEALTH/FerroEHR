---
paths: ["CHANGELOG.md", "changelog.d/**", "scripts/checks/changelog-*.sh", "Cargo.toml", "CITATION.cff", ".zenodo.json", "docker-compose.yml", "deploy/helm/**", ".github/workflows/release*.yml", ".github/workflows/*chart*.yml", ".github/workflows/publish-crates.yml", "scripts/release/**"]
---

# Changelog discipline (Keep a Changelog 1.1.0)

`CHANGELOG.md` at the repo root is the hand-curated release record
(https://keepachangelog.com/en/1.1.0/ + SemVer). It is enforced, not
optional:

- **Every PR that changes user-visible behaviour adds a fragment under
  `changelog.d/` in the same PR, and no PR edits `## [Unreleased]`.** The
  fragment is `changelog.d/<issue>-<kebab-slug>.<section>.md`, its content
  the entry as it will read in `CHANGELOG.md`; the format is
  `changelog.d/README.md`. User-visible = the REST surface, AQL semantics,
  validation behaviour, storage/migrations, configuration, CLI,
  container/compose/Helm artifacts, feature flags. The CI `changelog-guard`
  job (`scripts/checks/changelog-guard.sh`) fails the PR without a fragment
  (escape hatch: the `no-changelog` label, only for genuinely invisible
  changes such as internal refactors, CI and docs), except the cut of a
  pre-release, which it knows by its diff, and fails any PR that writes
  under `[Unreleased]`, label or not, because that section is the lines
  every open PR used to conflict on.
- A fragment's `<section>` is one of the standard subsections: `added`,
  `changed`, `deprecated`, `removed`, `fixed`, `security` (`### Added` and
  the rest at the cut). Write for the end user (what changed for them), not
  commit-message prose.
- **Releases are milestone-driven (owner 2026-07-20; milestones =
  releases):** the `vX.Y.Z` GitHub milestone collects the release's issues;
  the release is cut when the milestone reaches **zero open issues** (or
  the owner calls the cut and moves the stragglers to the next milestone).
  The release pipeline holds both ends: `plan` refuses a tag when no
  milestone is titled exactly as the tag or that milestone still holds an
  open issue or pull request, and names each one; the `milestone` job
  closes it once every other leg, crates.io included, has succeeded, and leaves it
  open with the failed leg named otherwise. Both call
  `scripts/release/milestone.sh`; after a manual or recovery release, check
  the milestone is closed and run
  `GITHUB_REPOSITORY=FerroHEALTH/FerroEHR bash scripts/release/milestone.sh close vX.Y.Z`
  when it is not.
- **The support period goes into every release's notes.** The release lane
  appends a "Support period" section to the notes it extracts: only the newest
  release is supported, and Cadasto B.V. keeps publishing security fixes, in
  the newest release, until the end of the month five years from the date on
  the `## [X.Y.Z] - YYYY-MM-DD` heading, month and year (CRA Art 13(8), (10)
  and (19), Annex II point 7, `docs/law/eu/cra/text.html`; `SECURITY.md`
  §Supported versions). The heading's date is therefore the
  release date, and a heading without one stops the lane. A pre-release
  (`vX.Y.Z-rcN`) promises no support of its own: its support period says it
  is a test build that receives no fixes and names the stable release below
  it in this changelog as the newest supported one (#4344).
- **The user information goes into every release's notes.** After the support
  period the lane appends an "Information and instructions to the user (CRA
  Annex II)" section linking `website/book/src/compliance/cra-user-information.md`
  in the frozen book of that tag (CRA Art 13(18), Annex II,
  `docs/law/eu/cra/text.html`). `scripts/checks/release-notes.sh` composes the
  URL and refuses notes without the link or the support period, in the plan job,
  so a refused release publishes nothing.
- **Cutting a release** (on a `release/vX.Y.Z` branch): run
  `scripts/release/changelog.sh --assemble X.Y.Z YYYY-MM-DD`, which writes
  `## [X.Y.Z] - YYYY-MM-DD` under a fresh empty `[Unreleased]` from the
  fragments in Keep a Changelog order (`--preview` shows it first), moves the
  `[unreleased]` link reference on, adds the version's, and `git rm`s the
  fragments (the `plan` job refuses a tag that still holds one). Every
  release, a pre-release included, writes its lead in `RELEASE_LEAD.md`, which
  its notes open with (`docs/release.md`). **A pre-release
  (`vX.Y.Z-rcN`) takes no changelog section and runs no `--assemble`**
  (`--assemble` refuses one, #7981): its PR touches neither `changelog.d/`
  nor `CHANGELOG.md`, the `plan` job composes its notes from the fragments
  at the tagged commit as the stable cut will write them, and the fragments
  stay for the stable cut, so each release candidate and the stable `X.Y.Z`
  carry every change since the last stable release (`docs/release.md`). Bump the
  workspace `version` in the root `Cargo.toml` (+ `Cargo.lock` via a
  `cargo check`, + `CITATION.cff` `version` and
  `date-released` (the `citation-guard` CI job enforces the version match),
  then re-render `.zenodo.json` (`bash scripts/render/zenodo-json.sh`, checked
  by the same job), + the ferroehr party statement's product version
  (`docs/conformance/party/ferroehr/statement.json` — the
  `statement-version.sh` step of `citation-guard` enforces the match) — it is GENERATED, never hand-edited, because Zenodo ignores
  `CITATION.cff` completely whenever a `.zenodo.json` exists
  (<https://help.zenodo.org/docs/github/describe-software/zenodo-json/>),
  (NOT the compose image tags: `docker-compose.yml` and the
  `docker-compose.terminology.yml` overlay pin the FerroEHR images at `:main`
  on main, and the release lane writes X.Y.Z into the copy it attaches,
  `scripts/release/quickstart-compose.sh`, #5003; the `compose-version-guard`
  CI job, `scripts/checks/compose-image-tags.sh`, refuses a release tag in the
  tree and `--release` holds the attached copy to the version; the hosted sandbox carries NO release-cut step: its compose defaults
  track the `:latest` release pointer and the release pipeline's `sandbox` +
  `sandbox-reseed` legs redeploy + reseed the Hetzner box automatically after
  the tag's images apply — `deploy/hosted/README.md`, #2974); the hosted DATABASE box pin in `deploy/hosted/cloud-init-postgres.yaml` moves AFTER the release publishes, since its index digest exists only then: a follow-up PR reads tag + digest from the registry, and step 6 of `deploy/hosted/sandbox-ferropix-rollout.sh` moves the box (#4252), + the chart's `appVersion` and
  `artifacthub.io/images` tags (#2890, the same sweep — details in the Helm
  chart bullet below), + the book's pinned versions — `website/book/src/installation/
  kubernetes.md` pins the chart `--version` and `image.tag`, and
  `website/book/src/verifying-releases.md` pins the release tag and the image
  tags in its examples; `docs-claims` catches all of them, the chart/image pins
  since the v4.0.0 cut shipped them stale and the verifying-releases asset names
  and substitution note since v4.0.5 froze two stale attestation examples into
  `/docs/v4.0.5/` (#2779)), run `bash scripts/release/preflight.sh vX.Y.Z`
  (the release `plan` job's checks, `docs/release.md`), merge the release PR,
  run the preflight again on the merge commit, then tag `vX.Y.Z` on it. The
  release workflow publishes the GitHub Release from the notes the `plan` job
  composes (the matching changelog section, or a pre-release's fragments at
  its tag) and **fails if the section of a stable release or the version
  match is missing**. Releases publish as OFFICIAL
  releases — `prerelease` is true only for an explicitly suffixed tag
  (`vX.Y.Z-rc1`, ...) — owner sign-off 2026-07-31.
- **The Helm chart, in the SAME release PR:** set `appVersion` and the
  `artifacthub.io/images` tags to X.Y.Z (the sweep step below), and give the
  chart a `version` nobody has published — EVERY release, not only on chart
  diffs. A chart change since the last tag may have raised it already; else
  the release PR does. Every
  release ships a DISTINCT packaged chart (the changes annotation is injected
  at package time), and an unbumped version collides with refuse-overwrite at
  the tag (#2818 — the pipeline's
  `plan` refuses that tag before anything builds). A pre-release takes a
  pre-release chart version (`20.0.1-rc1`), because `helm install` without
  `--version` skips only SemVer pre-release chart versions; the stable cut
  then takes the plain version (#4344). The pin guards (`docs-claims`,
  `compose-image-tags.sh`, `deploy/helm/validate.sh`) read a version with
  its pre-release suffix. Then
  regenerate whatever that change moved — the golden renders
  (`deploy/helm/validate.sh --update`) and the generated chart README
  (`helm-docs --chart-search-root deploy/helm/ferroehr --template-files
  README.md.gotmpl`). The chart version and `appVersion` are INDEPENDENT SemVer
  lines and stay so. "The `artifacthub.io/images` tags" means the entries
  marked `# party: first` only: the `# party: third` entries (FerroTERM and
  FerroBRIDGE) are separate products on their own release lines, pinned by
  tag and digest in `_helpers.tpl` and `values.yaml`, and the release sweep
  leaves them alone; bumping one is its own chart change.

  **`appVersion` is an ordinary cut step again (#2890):** the release-PR
  sweep sets the chart's `appVersion` and the `artifacthub.io/images`
  tags to X.Y.Z, then regenerates the chart README. The committed value
  equals the workspace version at all times —
  `scripts/checks/chart-appversion.sh` enforces the equality (run by the
  `chart-appversion` CI job and again by the release pipeline's `plan` at the
  tagged commit, where plan's own tag-equals-workspace check makes it
  transitively `appVersion == ${TAG#v}`). The publish lane's package-time
  injection (`helm package --app-version ${TAG#v}` plus
  `deploy/helm/release-facts.sh`, #2779) stays as belt-and-braces and is what
  keeps the between-releases `publish-chart.yml` dispatch correct;
  `artifacthub.io/changes` remains inject-only (#2107). The accepted cost is
  the window docker-compose.yml has always accepted: between the release
  merge and the tag's Containers leg, the committed tags reference images not
  yet published.
- **The chart publishes as the release pipeline's `chart` leg** (`build-chart.yml`,
  called by `release.yml` after the scanned tags apply; `publish-chart.yml` is
  the dispatch-only dry-run/recovery lane between releases): it refuses to
  overwrite a published chart version, checks that the `appVersion` image
  accepts the chart's rendered defaults, injects that release's
  `artifacthub.io/changes` from this changelog, pushes to
  `oci://ghcr.io/ferrohealth/charts`, attests it through Sigstore, and
  re-pushes the Artifact Hub ownership tag. A chart-only fix between releases
  uses the same lane by `workflow_dispatch` with `publish: true`, and whoever
  runs it raises the chart version on main in the next pull request.
  **A chart change needs a version above the newest release tag's**
  (`chart-version-guard`, `scripts/checks/chart-version-guard.sh`): between two
  tags the chart changes under one unchanged version, so pull requests do not
  fight over the number, and the first change after a tag raises it. The guard
  reads the tags alone; a version published without a tag is refused by the
  release preflight. **Never
  re-publish a chart version — bump it:** an OCI tag is MUTABLE, so `helm push`
  would silently replace it with a different digest, and the immutability the
  guards assume exists only because the lane enforces it.
- **A published release is IMMUTABLE.** GitHub release immutability is enabled:
  once a release is published, its assets and its tag cannot be modified. The
  release lane therefore creates the release as a **draft**, attaches the
  binaries, SBOMs and Sigstore bundles from the per-arch matrix, checks the
  expected asset set is complete, and only then publishes it — the freeze
  happens last, on purpose. The recovery path for a bad cut is **a new patch
  version**, never a retag.

  Do not confuse this with the chart lane one section above: a **GHCR OCI tag
  is still mutable**, which is exactly why `build-chart.yml` refuses to
  overwrite a published chart version. GitHub releases are immutable by the
  platform; container tags are immutable only because our lane enforces it.

- **The tag DOES produce an archived artifact — Zenodo is connected**
  (measured 2026-08-15: the v3.17.6 release archived as version DOI
  10.5281/zenodo.21940280 under concept DOI 10.5281/zenodo.21940279, the
  README badge's target). Two properties govern every cut: the deposit's
  FILES freeze at publication (record METADATA stays owner-editable in the
  Zenodo UI, files never), so `.zenodo.json` is verified before the tag and
  never after; and the metadata file only counts if Zenodo actually reads
  it — the v3.17.6 deposit IGNORED the then-committed InvenioRDM-record-shape
  file and archived GitHub's raw repo metadata (the full contributor list as
  creators), so `.zenodo.json` is rendered in the FLAT LEGACY DEPOSIT shape
  the help page documents
  (<https://help.zenodo.org/docs/github/describe-software/zenodo-json/>),
  generated from `CITATION.cff` by `scripts/render/zenodo-json.sh` and
  drift-checked by the `citation-guard` job. Whether a given deposit honoured
  the file is confirmed on the published record (its creators/title must be
  ours, not GitHub's), not assumed. The v3.17.6 record's own wrong metadata
  is only correctable by the owner in the Zenodo UI.
- **After the tag:** close the `vX.Y.Z` milestone (`gh api … milestones/N
  -f state=closed`) and make sure the NEXT milestone exists so triage always
  has a target. The milestone's closed-issue list + the changelog section
  together are the release's record. Then post a **status update on the
  public roadmap board** (`scripts/gh/project.sh update on-track "…"` —
  policy + honesty rules in `.claude/rules/project-board.md`): what the
  release shipped, what the next milestone targets, `--target` only from a
  real milestone due date. Give the next milestone its due date, then
  `scripts/gh/project.sh sync-dates` so the board's Roadmap timeline
  follows the re-milestoned issues.
- **Versioning split:** the product (workspace, `ferroehr-*`, tools, codegen
  tooling) follows the product SemVer (3.x line). The `openehr-*` **spec
  crates** publish to crates.io on their own independent SemVer line —
  permanently decoupled from the vendored spec versions (owner rulings
  2026-08-04, issue #1886 + same-day correction; the implemented spec pins
  live per generation — the emitted `Generation` enum (alone) in the
  generated crates, a literal crate-level `SPEC_VERSION` in the
  hand-written ones — full policy in
  `docs/VERSIONS.md` §Product and crate versioning); they release in
  lockstep and never with the product version.

- **Publishing the `openehr-*` crates (crates.io):** the crates ride the
  release cut. `release.yml` carries a `crates` leg (`needs` `plan` and the
  published GitHub release, real releases only, a leaf so a crates failure
  blocks nothing) that runs in the `crates-io` environment; that environment
  carries a **required reviewer**, so the pipeline PAUSES there and nothing
  reaches crates.io without an explicit approval. The leg is a green no-op on
  a cycle that changed no packaged crate content. Owner ruling 2026-08-27,
  issue #2836: the publish used to be a dispatch someone had to remember, and
  v4.0.6 shipped with the eight crates stepped to `0.0.42` and unpublished.
  `.github/workflows/publish-crates.yml` remains as the between-releases lane
  — the dry run (its default) and the recovery path when a release's leg fails
  — the same split `publish-chart.yml` has against `build-chart.yml`.
  **Trusted Publishing matches the top-level workflow FILENAME**, so each of
  the nine crates carries TWO publisher entries — one naming `release.yml`,
  one naming `publish-crates.yml` — both under repository
  `FerroHEALTH/FerroEHR` and environment `crates-io`; a missing entry is
  refused at the token exchange, and the release run's summary names that as
  the cause. Configuring the reviewer and the second entry set are owner
  clicks (crates.io, and Settings → Environments); until the reviewer exists
  the environment does not pause.

  Both lanes authenticate via **crates.io Trusted Publishing** (OIDC,
  `rust-lang/crates-io-auth-action`, `id-token: write`, the `crates-io`
  environment) and publish the nine `crates/*` members **one at a time in
  dependency order**, treating "already exists on crates.io index" as done —
  no long-lived crates.io token exists anywhere. The upload and its
  registry read-back are ONE implementation,
  `scripts/release/publish-crates.sh`, called from both; they cannot share a
  reusable WORKFLOW, because the OIDC `workflow_ref` claim names the calling
  workflow, so a shared one would hide which file each publisher entry must
  name while changing nothing about the identity. It is deliberately NOT
  `cargo publish --workspace`: that command is all-or-nothing at the START
  (it refuses the entire run if any member version already exists) while
  being non-atomic at the END, so a partial publish cannot be finished by
  re-running it. That combination stranded `openehr-its` and `openehr-adl` at
  `0.0.10` while six siblings reached `0.0.15` (issue #2211), and a split set
  is a broken graph for every consumer, not a cosmetic lag. The lane also
  reads the registry back before reporting success, so a publish that
  finished half the set fails instead of going green. Version bumps happen in
  the RELEASE pull request alone (#4555, #7091): `publish-crates.sh plan`
  picks the next lockstep version from crates.io by Cargo SemVer
  (`scripts/checks/semver.sh next`, #5353) when packaged content changed
  since the commit the newest version was packaged from; on the
  `release/vX.Y.Z` branch run
  `bash scripts/release/publish-crates.sh stamp "$(bash scripts/release/publish-crates.sh plan)"`,
  commit the manifests and both lockfiles, and label the pull request
  `no-crate-bump`. A real release's plan and the real publish run `in-step`,
  which refuses a tree that does not carry the planned version, and `publish`
  refuses changed content under a version crates.io already holds; the
  `crate-version-guard` CI job and the local push hook refuse any other pull
  request that edits the version (full rule in
  `.claude/rules/crates-publishing.md`). Rehearse with the
  `publish-crates.yml` dry run, or locally with `plan`, `stamp` and
  `cargo publish --workspace --dry-run --allow-dirty` (the whole-workspace form is still
  the right DRY RUN: nothing is uploaded, so its all-or-nothing behaviour
  costs nothing and it checks every member together). The very first release
  of a crate cannot use OIDC (crates.io requires an existing crate to
  configure a Trusted Publisher) — it is pushed manually with a scoped API
  token, after which the crate's two Trusted Publisher entries are configured
  on crates.io as described above.

## Security fixes, advisories and the per-release reviews

Manufacturer duties under the CRA (`docs/law/eu/cra/text.html` Annex I Part
II) and the EHDS (`docs/law/eu/ehds/text.html` Art. 28, Annex II 1.1), checked
by whoever cuts the release, on the `release/vX.Y.Z` branch, before the tag.
The first two rules are checked by `scripts/checks/changelog-security.sh`: the
CI `changelog-guard` job runs it over `[Unreleased]` with every fragment folded
in (`scripts/release/changelog.sh --check-preview`) on every pull request,
and the release `plan` job over the section being cut. In a fragment, the
reason line is the one `changelog.d/*.security-reason.md` and each entry is a
`changelog.d/*.security.md` (`changelog.d/README.md`). The documentation checks at
the end of this list run in the release lane. The hazard-log and claims reviews
have no check and are refused by hand. `scripts/release/preflight.sh vX.Y.Z`
runs every check of the release lane before the tag (`docs/release.md`).

- **A security fix ships alone, or says why not** (Annex I Part II(2): "where
  technically feasible, new security updates shall be provided separately
  from functionality updates"; `SECURITY.md` §Supported versions). A release
  whose `### Security` entries sit beside any other change subsection
  (`### Added`, `### Changed`, `### Fixed` and the rest) is refused unless its
  `### Security` section opens with a line
  `Shipped with functional changes because: <reason>`, naming why a
  security-only patch was technically infeasible (the fix is only correct
  with a behavioural change; the code it fixes was already replaced on
  `main`). The release notes are extracted from that section, so the reason
  reaches them. "The next release was due anyway" is not a reason: cut a
  security-only patch from the last release's state instead.
- **Every `### Security` entry names its advisory** (Annex I Part II(4) and
  (8); `SECURITY.md` §Security advisories). Each entry carries the `GHSA-…`
  identifier of the repository advisory published with the release, or, for
  a dependency bump that the OpenVEX documents show does not affect any
  shipped artefact, the path of that VEX statement under `security/vex/`,
  which must exist. An entry with neither refuses the cut. Publishing the
  drafted advisories is a step of the cut, in the same hour the GitHub
  release is published (`docs/post-market.md`, "A fixed vulnerability's
  advisory").
- **The hazard log is reviewed when the logging component changes** (EHDS
  Annex II 1.1). A release whose diff since the previous tag touches
  `app/ferroehr/src/system_log/`, `app/ferroehr-rest/src/system_log/`, the
  ITI-81 route in `app/ferroehr-rest/src/extensions/fhir.rs` or
  `app/ferroehr/src/storage/marks.rs` re-reads
  `website/book/src/compliance/hazard-log.md` against that tree (each named
  test still exists and still asserts the control), and adds a row to its
  version table, in the release PR.
- **The public claims are reviewed every release** (EHDS Art. 28). The release
  PR adds a row to the review record of
  `website/book/src/compliance/claims-review.md` after reading the texts that
  page lists, and fixes any misleading claim in the same PR.
- **The technical documentation follows the logging component** (EHDS Art.
  30(2): changes to a harmonised software component are "reflected in the
  technical documentation"; Art. 37(1); CRA Art. 31(2)). The tree is
  `docs/technical-documentation/`. A release whose diff since the previous
  release touches a module of the logging component (the four paths of the
  hazard-log bullet above, which are `docs/architecture.md`'s list and the
  `LOGGING_PATHS` of `scripts/checks/technical-documentation.sh`) updates, in
  the release PR, the tree file the change affects and adds a row to the
  revision table in `docs/technical-documentation/README.md`. The cut runs
  `bash scripts/checks/technical-documentation.sh --since <previous tag>`,
  with the previous tag taken by version order from `git ls-remote` of
  origin (`bash scripts/release/plan.sh prev-tag vX.Y.Z`, the first below the
  new one; a pushed tag counts whether or not its release published), never by
  ancestry, and a failure refuses the cut. A module added to or removed from
  the logging component changes all three lists in the same PR.
- **The CRA risk assessment follows the security-relevant paths** (CRA Art.
  13(3): the assessment "updated as appropriate during a support period";
  Art. 13(14): products of a series "remain in conformity" as their design
  changes; `docs/law/eu/cra/text.html`). The paths are declared on
  `website/book/src/compliance/cra-risk-assessment.md` §Security-relevant
  paths, between its `security-relevant-paths` markers. A release whose diff
  since the previous release touches one of them adds a row to that page's
  Revisions table in the release PR. The cut runs
  `bash scripts/checks/cra-risk-assessment.sh --since <previous tag>` beside
  the technical-documentation check, and a failure refuses the cut; the same
  script refuses a declared path that no longer exists, so a moved module
  updates the list in its own PR.
- **Each release keeps its documentation for ten years** (EHDS Art. 30(3); CRA
  Art. 13(13)). Nothing extra is cut for it: the tree travels in the signed
  tag (the `release-tags` ruleset forbids deleting or moving it) and in the
  Zenodo deposit of the release, and the book pages it cites are frozen at
  `/docs/vX.Y.Z/` by the docs-freeze leg. Never delete a release tag or a
  frozen book version. When an EU declaration of conformity exists, it is a
  release asset of each release it covers (EHDS Art. 39(4)) and the cut adds
  it to the expected-asset check.
- **The information sheet and the instructions for use ride every release**
  (EHDS Art. 30(1)(d), Art. 38; recital 37). The draft job of `release.yml`
  runs `bash scripts/release/accompanying-documents.sh <tag> .`, which cuts
  `ferroehr-<tag>-information-sheet.md` and
  `ferroehr-<tag>-instructions-for-use.md` from the tag's
  `website/book/src/compliance/information-sheet.md` and
  `instructions-for-use.md` (plain-text Markdown, links rewritten to the
  frozen book of that tag, version and release date stamped under the
  title), attaches both to the draft, and the publish job's expected-asset
  check refuses to publish a release without them. The three images carry an
  `eu.ferroehr.image.accompanying-documents` label naming where those two
  assets are. A change to either page that adds or changes a configuration
  key, a limitation or a maintenance task is reviewed against the code like
  any other book page; the two pages are re-read in the release PR beside the
  claims review.

## Withdrawing a release

A release found not to conform is withdrawn, never edited, deleted or
retagged (EHDS Art 30(1)(i) and (j), `docs/law/eu/ehds/text.html`; CRA Art
13(21), `docs/law/eu/cra/text.html`). The order, from `docs/post-market.md`:

1. The finding has a row in `docs/registers/non-conforming-versions.tsv` whose
   `versions` column names the release.
2. The correcting release ships through the ordinary cut above, as the next
   patch (there are no maintenance branches).
3. `scripts/release/withdraw.sh <version> --to <correcting version>
   [--chart <chart version>]`, first with `--dry-run`, then without. It
   refuses a version the register does not name and a correcting release
   that is not a later published release; it moves the `<major>.<minor>` and
   `latest` tags of `ghcr.io/ferrohealth/ferroehr`, `ferroehr-viewer` and
   `ferroehr-postgres` that still point at the withdrawn digest (with
   `docker buildx imagetools create`, the command the release lane's
   `scan-and-tag.yml` uses); it leaves the `<version>` and `sha-<commit>` tags,
   the digests and the GitHub release in place; and it prints the advisory
   text, the `SECURITY.md` line, the notices to the authorities and to users,
   and the register columns to fill. An OCI chart registry cannot mark one
   chart version deprecated, so the chart version is named in the advisory
   and `SECURITY.md` instead; the script says so.
4. Post the notices, add the `SECURITY.md` line in a PR, and fill the
   register row. `scripts/release/withdraw.sh --self-test` drives the script
   against stub `docker`, `gh` and `helm` tools.
