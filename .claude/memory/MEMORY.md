# Memory index

- [Family architecture](family-architecture.md): owner 2026-10-25, five servers (FerroEHR, FerroBRIDGE, FerroFED, FerroPIX, FerroTERM) that reach each other only over published protocols; shared crates for cross-cutting work; FerroEHR implements no FHIR, OMOP, federation or IHE profile; nothing hand-written that a shared crate covers
- [Licence is BUSL 1.1](license-busl.md) — app+tooling BUSL-1.1, the eleven openehr-* crates MIT OR Apache-2.0 since 2026-12-12; holder Cadasto B.V.; never call it "open source"
- [Sibling products](sibling-products.md): the four sibling products and the shared-crate repos beside this checkout; never edit one from here
- [Owner work style](owner-work-style.md) — defer nothing, proper rewrites over quick fixes, specs re-read first-hand, never copy a number forward
- [Autonomous phase flow](autonomous-phase-flow.md) — PR+merge each phase, checkout main, start the next without asking
- [Merge on local gates](merge-on-local-gates.md): superseded; nothing merges before `conclusion` is green, every PR through auto-merge and the merge queue
- [Worker cap](max-five-concurrent-workers.md): up to 10 implementation workers at once since 2026-11-03 (was 5 from 2026-10-19), all on Opus through the Agent tool
- [One worker per phase, hard fences](one-worker-per-phase-hard-fences.md) — one worker per refactor phase with file fences; reverts orchestrator-only
- [Concurrent sessions share this tree](concurrent-sessions-shared-tree.md): explicit-pathspec commits, scoped gates, one `./target` for the main checkout, `cargo clean` above ~30 GB
- [CI under 20 minutes](ci-under-20-minutes.md): owner 2026-11-09, every pull-request and merge-group run under 20 minutes, queue included; a merge-group run is light (build, guards, a smoke set) and the full suite runs on the pull request; a verified push to main only writes caches and publishes
- [Session workflow gotchas](session-workflow-gotchas.md) — CI/PR/background-task/release-leg traps; read before pushing or running long jobs
- [En-route findings always filed](en-route-findings-always-filed.md) — file out-of-scope findings and fix tractable ones in the same branch
- [Foundation-first sequencing](foundation-first-sequencing.md) — a systemic defect class gets a full-repo sweep before the next audit unit
- [SM is never cited](sm-not-an-authority.md): owner 2026-12-01, the Service Model is being deprecated, never cited and not vendored; the oracles are what goes in and comes out, the service layer is our own design
- [Spec-chapter audit programs](spec-chapter-audit-programs.md) — milestone=component, issue=chapter, sub-issue per section, fix-first
- [Component fixes ride the current patch](component-fixes-ride-current-patch.md) — closed program → the fix joins the current patch milestone
- [Console wire spec-check](console-wire-spec-check.md) — verify each endpoint the viewer consumes against the docs text; fix the CDR, not the UI
- [Admin UI deprioritized](admin-ui-deprioritized.md) — server first; compose with explicit service names, never bare `up`
- [Served OpenAPI is native](served-openapi-is-native.md) — serve only the utoipa document; vendored OAS is codegen input only
- [Comments: less is more](comments-less-is-more.md) — RFC 505/1574 budgets; essays live on the issue/PR
- [CNF design record is permanent](cnf-strategy-doc-kept-permanently.md): Veredictum `ARCHITECTURE.md`, read at the remote tag; input, not authority, while Veredictum is rewritten
- [Measurement environment discipline](measurement-environment-discipline.md) — idle box, envelope-matched compose limits for measured runs
- [Verified commits hard rule](verified-commits-hard-rule.md) — every commit signed; CI commits only via the Git Data API
- [Commit-subject attribution tokens](commit-subject-attribution-tokens.md) — the commit-msg hook deletes lines with attribution literals
- [Official CLI/tooling first](official-cli-tooling-first.md) — official CLIs for tool-managed artifacts (sqlx-cli …)
- [Verify crate versions from live sources](verify-crate-versions-live.md) — check crates.io/docs.rs before pinning
- [SVG text: keep owner wording](svg-text-owner-wording.md) — adjust geometry, never approved chart wording
- [Published crates cite specs only](published-crates-cite-specs-only.md) — openehr-* sources never reference AMB ids or instrument paths
- [BMM v3 on hold](bmm3-on-hold.md) — v3-only issues get on-hold + blocked-by #1920
- [Multi-gen refactor: no legacy carried](multi-generation-refactor-no-legacy.md) — #1936 residue removed or filed under #1936
- [Worktrees for parallel branches](worktrees-for-parallel-branches.md): allowed (owner 2026-10-19), only at .claude/worktrees/<name>; each worktree builds into its own target (2026-11-09); clean a target over 30 GB or a deps/ over 200k entries (#5248)
- [K8s testing uses a compose postgres](k8s-testing-uses-compose-postgres.md) — never deploy postgres into the test cluster
- [This is a rewrite, not inherited code](rewrite-not-inherited-code.md) — existing code never assumed correct; breaking changes over bad code
- [One Closes keyword per issue; current milestone always](pr-closes-one-keyword-per-issue.md) — "Closes #1, #2" closes only #1
- [Migrations are append-only](migrations-are-append-only.md) — v6.0.0 restarts from one baseline per set (2026-11-20); never edit a migration present at the latest release tag
- [Rewrite fn docs on update](rewrite-fn-docs-on-update.md) — fully rewrite a touched fn's doc comment; include `///` in old_string
- [UNLOGGED node rejected](unlogged-node-rejected.md) — never re-propose reduced-durability storage tiers
- [Public comments: one and short](public-comments-one-and-short.md) — one short comment on external threads; edit, don't add
- [No AI tells in prose](no-ai-tells-in-prose.md) — HARD RULE: the banned word/hedge/flattery list applies to all human-read prose
- [Gate parity + caller sweeps](gate-parity-and-caller-sweeps.md) — local gates mirror CI flags verbatim; sweep every caller of a tightened check
- [Veredictum: other session](veredictum-other-session.md): never touch the Veredictum checkout or local cache; read the remote at the pinned tag; being rewritten, its verdicts are not authority
- [Sandbox runs on Hetzner; DSN in the box .env](sandbox-dsn-is-neon-injected.md) — Neon direct endpoint, never the -pooler host
- [History rewrite 2026-08-31](history-rewrite-2026-08-31.md) — main disjoint from tags ≤ v4.0.13
- [No lint suppressions in source](no-lint-suppressions-in-source.md) — fix findings; `#[expect]`/`#[allow]` only in tests or third-party macro expansions
- [Main ruleset review lifted](main-ruleset-review-lifted.md) — review in-session, then `gh pr merge --auto`; never `--admin`
- [Slim feature lanes: gate helpers](slim-feature-lanes-gate-helpers.md) — run the three `--no-default-features` clippy combos before rest/server pushes
- [Never soft-reset onto a moved base](never-soft-reset-onto-moved-base.md) — merge main before squashing; check `git diff --stat HEAD origin/main`
- [Test-lint relaxations in tests/it/main.rs](expect-used-in-integration-test-helpers.md): one `#![expect]` block per test binary (owner 2026-11-02, #4767); a new tests/it file adds no header
- [Book numbers are generated includes](book-numbers-are-generated-includes.md) — measured numbers on the site come from scripts/render generators
- [Licence stamp follows the FerroLICENCE design](licence-stamp-follows-ferrolicence-design.md) — stamp copy equals design.md §7; KATs pin it
- [Compliance corpus direction](compliance-corpus-direction.md) — CDR checkable against vendored EU/NL/DE/CH law; never claim "compliant"
- [Next milestone in a fresh session](next-milestone-in-fresh-session.md): superseded by the autonomous loop; move on after a cut unless the owner asks for a pause
- [Sandbox VETDF: resolved at 231/91](sandbox-vetdf-remaining-two.md) — two LOINC-side refusals are pinned source defects
- [Law corpus publisher facts](law-corpus-publisher-facts.md) — GII, BGBl, Fedlex fetching traps
- [No stress test in v4.3.0](no-stress-test-v430.md) — #3098 (LTO) moved rather than landing unmeasured
- [Research reports go to files](research-reports-go-to-files.md) — write research deliverables to a file at once
- [Boot refusals vs chart postures](boot-refusals-vs-chart-postures.md) — check new refusals against deploy/helm/ci/*-values.yaml
- [New issues go to the current milestone](new-issues-go-to-current-milestone.md) — one milestone at a time; en-route issues join the current one, whatever its version
- [Storage rewrite is greenfield](storage-rewrite-is-greenfield.md) — #3337: new one-concern migration sets, old databases refused at boot
- [Rewrite needs baseline and harness](rewrite-needs-baseline-and-harness.md) — a perf rewrite ships its measurement program first
- [Platform shape: single tenant, FerroBRIDGE](platform-shape-single-tenant-ferrobridge.md): one instance per tenant; secondary use via FerroBRIDGE over batch AQL; no FHIR face; each product its own SMART resource server
- [API commits are unsigned](api-commits-are-unsigned.md) — never commit via the GitHub API with the user's token
- [Release PR: chart bump + third-party images](release-pr-chart-and-third-party-images.md) — bump `Chart.yaml` version every release
- [No CNF perf runs during the rewrite](no-cnf-perf-runs-during-rewrite.md) — wire before/after is #3452; #3350 is the only measurement
- [Rewrite breaks everything; shipped = released](rewrite-breaks-everything-shipped-means-released.md) — no shims; unreleased files are editable
- [Design record updated in the same turn](design-record-updated-in-the-same-turn.md) — plan, design comment and issues updated together
- [OPT 1.4 format is the XSD](opt14-format-is-the-xsd.md) — the ITS-XML schema defines OPT 1.4 validity
- [Many issues per PR](many-issues-per-pr.md) — batch six to ten related issues per PR, one Closes line each
- [Release line](v5-withdrawn-rewrites-are-v431-v432.md): the 2026-10-19 themed line (v5.0.0 demographics, v6.0.0 platform refactors); v5.0.0 and v5.1.0 are cut, read the live milestones
- [Update-branch is unsigned](update-branch-is-unsigned.md): never `gh pr update-branch`; merge origin/main in locally, signed, and push without force
- [History rewrite 2026-09-16](history-rewrite-2026-09-16.md) — never resolve "latest release" by ancestry
- [Release cut 2026-09-16 lessons](release-cut-2026-09-16-lessons.md) — signed tag, crates-io approval, sandbox leg across storage generations
- [Release cut 2026-10-15 lessons](release-cut-2026-10-15-lessons.md) — the release reads the TAG tree; run vex-linkage and vex-coverage before tagging or the version burns
- [New crate first publish is standalone](new-crate-first-publish-standalone.md) — first publish alone from a local dirty manifest
- [Repo moved to FerroHEALTH](repo-moved-to-ferrohealth.md): ghcr.io/ferrohealth, board orgs/FerroHEALTH/projects/2; the sibling products moved too
- [Native issue types and fields](native-issue-types-and-priority.md) — type/priority/effort via scripts/gh/fields.sh; read issues with `--json`
- [Caching must stay replica-safe](caching-replica-safe-only.md) — no cache that blocks multiple replicas; signature verification stays strict per read
- [FerroPULSE usage report](ferropulse-usage-report.md): daily default-on report from every family product to FerroPULSE; FerroEHR side #3577
- [Respond in English](respond-in-english.md) — always reply in English, even to Dutch messages
- [Refs PR can close an issue](refs-pr-can-close-issue.md) — check closingIssuesReferences before merging a plan-only PR
- [Usage report stays default-on (accepted risk)](usage-report-default-on-accepted-risk.md) — owner chose on-by-default over the #3580 opt-in reading; do not re-propose
- [EHDS/CRA manufacturer posture](ehds-cra-manufacturer-posture.md) — Cadasto B.V. manufacturer per release (A73 adopted); FerroEHR+FerroBRIDGE one EHR system; v4.3.6 = readiness
- [Migration headers keep the old holder](migration-headers-keep-old-holder.md) — released migrations keep "Vernum Projecten B.V."; editing breaks the sqlx checksum
- [Tests run in PR CI](tests-run-in-pr-ci.md) — never run nextest/cargo test locally (RAM); local = fmt/clippy/check/doc; tell every worker
- [Cadasto hosting and certifications](cadasto-hosting-and-certifications.md) — Cadasto may host FerroEHR (operator+processor); ISO 9001/27001/NEN 7510 are org-level, never "FerroEHR certified"
- [Push PR fixes without asking](push-pr-fixes-without-asking.md) — fixing a red PR: commit + push to its branch, no permission prompt
- [Stacked PRs after a squash merge](stacked-prs-after-squash.md) — rebase --onto the lower PR's last commit; lease-push to the exact remote sha
- [Greenfield: breaking changes OK](greenfield-breaking-changes-ok.md): remove superseded routes and keys outright; a named refusal lives one release only (2026-11-09)
- [FerroHEALTH is the family name](ferrohealth-umbrella.md): family-level docs live in the FerroHEALTH book, not FerroEHR's; the umbrella repo is paused (owner 2026-10-25)
- [Podman, not Docker](podman-not-docker.md) — podman for containers and Kubernetes (kind, podman provider); DOCKER_HOST to the podman socket
- [Podman load lock](podman-load-lock.md): workers take turns on the shared podman machine through one lock file taken atomically with `ln` and released with `unlink`, one sweep at a time; an empty lock goes to the orchestrator
- [Agent pushes release tags](agent-pushes-release-tags.md): the session merges the release PR through the queue, pushes the signed tag, approves crates-io, closes the milestone; nothing waits on the owner
- [FerroUI](ferroui.md): every family console draws in FerroUI, pinned exactly; uniform design, shared components, server-rendered since FerroUI 0.6, all consoles move in lockstep with each FerroUI release
- [Support: newest release only](support-newest-release-only.md): owner 2026-10-19: only the newest release is supported; CRA five years = product-wide fix commitment, shipped only in the newest (Art 13(8), 13(10))
- [Release closes milestone](release-closes-milestone.md): release.yml refuses a tag whose milestone is missing or not empty and closes it after every leg; check it after a manual or recovery release; owner 2026-10-19 (#3858)
- [Helm and Kubernetes in Podman](helm-kubernetes-in-podman.md): owner 2026-10-25, test charts locally on kind over Podman; install helm when missing; never build images locally
- [Console UI mode](reactive-console-ui.md): owner 2026-10-29 (FerroUI #510), server-rendered consoles with plain script modules and no WebAssembly; supersedes the reactive ruling of 2026-10-25
- [No hand-written copies](no-hand-written-copies.md): owner 2026-10-25, the family rule; use the shared crate a family repo publishes, and add a missing piece there, never a local copy
- [FerroEHR has no production installs](ferroehr-no-production-installs.md): as of 2026-11-01 nobody runs FerroEHR in production; skip data-preserving upgrade work for old data unless the owner says otherwise
- [Preflight on the merge commit](preflight-merge-commit-before-tag.md): run scripts/release/preflight.sh on the release PR's merge commit before tagging
- [Ratchet PR without a token](ratchet-pr-no-token.md): the ratchet-tighten PR starts no CI; close, reopen and arm auto-merge; no PAT
- [Capacity targets](capacity-targets.md): own harness 4,000 to 5,000 rps within the p99 targets, cdr-benchmark v0.19.0 at 8,000 ops/s, low CPU, memory and data, access path and log on
- [CDR mechanism, application policy](cdr-mechanism-app-policy.md): the CDR ships the generic mechanism; national rules and controller policy are content from the deployment; owner 2026-11-15
- [Definitions change in place](definitions-change-in-place.md): until a production release, shipped definitions change in place at v1.0.0; owner 2026-11-14
- [Draft classes in openehr-rm](draft-classes-apache.md): the generated draft classes ship in openehr-rm behind `draft`, on crates.io under the crate licence (MIT OR Apache-2.0 since 2026-12-12); owner 2026-11-14
- [v6.0.0 is the clean major](ferroehr-v6-major.md): everything done the clean, proper, new way with no legacy; owner 2026-11-16
- [FerroSMART in v6](ferrosmart-in-v6.md): FerroSMART is the family's SMART App Launch 2.x authorization server; v6.0.0 depends on it; owner 2026-11-16
- [Quiet-host perf runs](quiet-host-perf-runs.md): load and capacity runs only in a quiet window with nothing else running
- [Publish dispatch approved](publish-dispatch-approved.md): the orchestrator dispatches publish-crates and publish-chart and approves their gates itself, between releases too
- [Hosted operations approved](hosted-ops-approved.md): the orchestrator may operate the hosted sandbox and its database over SSH, plan and rollback first; owner 2026-11-22

## Family rules (carried in every FerroHEALTH repository, 2026-11-09)

- [FerroHEALTH not in production](ferrohealth-not-in-production.md): no product runs in production, so a wrong design is refactored or rewritten outright with no compatibility layer; owner 2026-11-19
- [New design, no legacy](new-design-no-legacy.md): a breaking release builds the new design in full and keeps nothing of the old; never relay a worker's kept-for-compatibility choice as a question; owner 2026-11-14
- [Findings drive redesign](findings-drive-redesign.md): a scenario or test the design cannot handle is a design finding, never worked around in a fixture or probe; owner 2026-11-14
- [Verify old issues first](verify-before-implementing-old-issues.md): check an older issue against main and the current spec before building it; close what is done or obsolete with evidence; owner 2026-11-16
- [Orchestrator files cross-repo gaps](orchestrator-files-cross-repo-gaps.md): the orchestrator files every gap a worker finds in another family repo, without asking the owner; owner 2026-11-10
- [Backlog fix comments](backlog-fix-comments.md): when a fix for a Cadasto/FerroHEALTH-backlog issue merges, comment there and set it to In review; owner 2026-11-17
- [Efficiency first](efficiency-first-rust.md): stable, fast, low on storage, CPU and RAM; no needless clones, allocations or forwarding layers; owner 2026-11-16
- [Spec over test suites](spec-over-test-suites.md): external conformance suites are regression signals, never the oracle; owner 2026-11-16
- [Quick start from the release download](quickstart-from-release-download.md): one self-contained compose.yaml per product as a release asset, fetched with curl; no clone, no bundle; owner 2026-11-10
- [Remove worktrees after merge](remove-worktrees-after-merge.md): remove each worktree, its branches and its build folder as soon as its PR merges
- [PostgreSQL 19](postgresql-19.md): every product with a database runs, tests against and documents PostgreSQL 19; 18 and older dropped; owner 2026-11-21
- [No compatibility shims](no-compat-shims.md): refactors break APIs freely and leave no deprecated item, alias, re-export or stub; a removal refusal lives ONE release, then is deleted fully; no legacy support ever; owner 2026-11-01, 2026-11-09
- [No half solutions](no-half-solutions.md): build what the issue asks the proper way and validate the need against its consumer first; a breaking change moves the minor version, never shape a design to dodge semver; owner 2026-11-08
- [EHDS above openEHR](ehds-above-openehr.md): where Regulation (EU) 2025/327 conflicts with a standard's text the Regulation wins; never revert EHDS behaviour to pass a conformance row; owner 2026-11-09
- [Terminology via the server](terminology-via-server.md): every production value map goes through a FHIR terminology server over ferrobridge-term; embedded or offline maps are test-only; owner 2026-11-09
- [Workers on Opus only](workers-on-opus-only.md): every subagent is model opus; never Fable, Sonnet or Haiku as a worker; owner 2026-10-30
- [No workflows for workers](no-workflows-for-workers.md): start workers with the Agent tool only, since a workflow agent cannot be messaged; owner 2026-11-01
- [Worker scratch subfolders](worker-scratch-subfolders.md): scratch files under the worker's own scratchpad subfolder, never the root; check a file is yours before --body-file and re-read the PR body; 2026-10-20
- [Worker wait loops](worker-wait-loops.md): no self-matching pgrep waits, one wait per output, push a finished branch, stop a process by PID and never pkill; 2026-10-16
- [Workers never idle on the merge queue](workers-never-idle-on-merge-queue.md): start the next independent issue in a fresh worktree while a PR waits in the queue; owner 2026-11-03
- [Workers own every open PR](workers-own-every-open-pr.md): drive every PR you opened to merge; the orchestrator sweeps every open PR after each merge, red main first; owner 2026-11-01, 2026-11-03
- [PR backlog discipline](pr-backlog-discipline.md): several open PRs are fine if each merges cleanly; disjoint files, no stacked PRs, every PR tracked to its merge; owner 2026-10-17
- [Admin bypass stays](admin-bypass-stays.md): the org-admin bypass on main stays in every family repo; nobody merges through it; owner 2026-10-21
- [Decide, do not ask](decide-dont-ask.md): make tracker, design and release calls yourself and act; ask the owner only when a tool is refused; owner 2026-11-03
- [Autonomous loop](autonomous-loop.md): never stop and never wait idle; keep working the issues while PRs drain; owner 2026-10-17
- [Always a next milestone](next-milestone-always.md): every repo keeps a milestone with a due date after the active one; owner 2026-11-03
- [Shared-crate blockers](shared-crate-blockers.md): every filed issue gets a milestone; a shared-crate defect goes in the owner repo's current milestone with a worker at once; no consumer workaround; owner 2026-11-07
- [Family toolchain](family-toolchain.md): newest stable Rust as toolchain, the toolchain minus one as MSRV; never lower an MSRV; owner 2026-10-21
- [Memory lives in the repo](memory-lives-in-repo.md): every learning is a tracked file here, never a per-user note; owner 2026-09-04
- [Signed commits and the merge queue](merge-queue-signed.md): main takes only signed commits through the merge queue; no commit-message line starts with "-" or a git header word; 2026-11-09
- [PR auto-merge](pr-auto-merge.md): arm gh pr merge <n> --auto as its own command the moment a PR opens; no --squash, --delete-branch or --admin; owner 2026-09-04
- [Lean comments, no history](lean-comments-no-history.md): comments rare and short, describing only the current code; a changed comment is rewritten whole, never extended with the old way; owner hard rule 2026-11-23
- [Family memories in every repo](family-memories-every-repo.md): a family-wide owner rule goes into every FerroHEALTH repo's `.claude/memory` through a merged PR; owner 2026-11-23
- [Mermaid diagrams](mermaid-diagrams.md): every diagram is a mermaid block, never ASCII art; render each fence before a PR; owner 2026-11-24
- [Act on the named scope](act-on-the-named-scope.md): a bulk action on
  issues, PRs or repos covers only the repository or set the owner named; it
  is never widened to the whole family on the orchestrator's own reading
  (owner 2026-11-23)
- [Active milestone only](active-milestone-only.md): every workable issue goes
  into the release being worked on now; the far milestones (v0.1.0, v1.0.0)
  only hold work blocked on another release or upstream (owner 2026-11-24,
  every family repo)
- [Benchmark before stable](benchmark-before-stable.md): Benchmarks never
  block a release candidate, but every product measures performance against
  its previous release before a stable release; FerroHEALTH ships
  enterprise-grade, not slow, software
- [Challenge every conformance gap](challenge-every-conformance-gap.md): Every
  conformance badge, self-assessment or pass list below 100% is challenged,
  including rows marked not-applicable, upstream or partly met; none is
  accepted without spec evidence
- [Every measure a badge](every-measure-a-badge.md): Every conformance
  measurement a FerroHEALTH product makes shows as a README badge generated
  from the committed data and held by CI, as FerroBRIDGE does
- [FerroEHR v6 RC first](ferroehr-v6-rc-first.md): FerroEHR v6.0.0 ships as
  release candidates first; the stable tag waits for the owner after
  hosted-box testing
- [FerroSMART v1 not yet](ferrosmart-v1-not-yet.md): Do not start work on
  FerroSMART's ferrosmart-v1.0.0 milestone until the owner says so
- [FerroUI in scope for components](ferroui-in-scope-for-components.md):
  Workers may change FerroUI to add or improve components a product needs;
  FerroUI is no longer excluded for that
- [File upstream reports](file-upstream-reports.md): upstream reports are
  filed on the upstream's own tracker, after an independent check against the
  current spec text (owner 2026-12-08)
- [Never delete tags](never-delete-tags.md): A pushed release tag is never
  deleted or moved; a wrong tag is superseded by the next patch version
- [No openEHR SM citations](no-openehr-sm-citations.md): the openEHR SM
  (Service Model) is never cited as an authority in any family repo, because
  SM is being deprecated (owner 2026-12-01)
- [No parking behind cascades](no-parking-behind-cascades.md): Never park
  finished work because it forces a family version cascade (a fhir-types
  minor, ihe-* bumps); run the cascade at once across the repos
- [No stacked PRs on a squash queue](no-stacked-prs-squash-queue.md): The
  FerroHEALTH merge queues squash, so stacked PRs conflict once the lower one
  lands; land one PR at a time, or let the top PR carry the stack and close
  every issue it delivers
- [No unencrypted DB traffic](no-unencrypted-db-traffic.md): No shipped
  config, compose file, probe or hosted box in the family connects to
  PostgreSQL without verified TLS; unverified_transport is an operator escape
  hatch only
- [Official specs lead](official-specs-lead.md): the EU texts and the official
  HL7, IETF and OpenID specifications lead every design; a product's own
  architecture document only records what was built and never decides (owner
  2026-11-23, every family repo)
- [An RC needs a Kubernetes test](rc-needs-kubernetes-test.md): No FerroEHR
  release candidate is cut until the Helm chart is proven on a local
  Kubernetes cluster run under podman
- [Re-check blocked issues](recheck-blocked-issues.md): Blocked and
  upstream-report issues are re-checked against upstream on a cadence; the
  open list never only grows
- [Releases before v0.1.0](releases-before-v0-1-0.md): Products heading to
  v0.1.0 keep cutting v0.0.x releases for work that must ship before it;
  v0.1.0 holds the stable release with full docs
- [The viewer is a demo](viewer-is-a-demo.md): The FerroEHR Viewer is a demo
  and showcase only, never an EPD in production; integrators build their own
  EPD on the FerroEHR CDR, so viewer work stays simple
- [xShare Bronze in v6](xshare-bronze-in-v6.md): the xShare industry label
  Bronze (EEHRxF Yellow Button Download and One-time Share) is part of
  FerroEHR v6.0.0, with eIDAS- and GDPR-compliant authentication; Silver
  follows (owner 2026-11-23)
- [Badge icons](badge-icons.md): every README badge shows an icon and a label from the family vocabulary (githubactions, github, the scale and shield-check pictograms, rust, docsdotrs, docker, mdbook, sonarqubecloud, europeanunion, openid, the badge-logos pictograms for specifications), held by `badge_logo_readme` in CI; owner 2026-12-09
