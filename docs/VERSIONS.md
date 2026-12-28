# Pinned Version Matrix

The single source of truth for every version pin in this project. If this file
and a config file (`Cargo.toml`, `rust-toolchain.toml`, CI workflows) disagree,
fix the drift — do not let either silently win. For third-party Rust crate
versions specifically, the root `Cargo.toml` `[workspace.dependencies]` table
is authoritative (see "Rust dependency pins" below); this file records the
platform, language, database, and openEHR specification pins.

## Product and crate versioning

The **product** version (the workspace `version` in the root `Cargo.toml`,
inherited by the `ferroehr-*` application crates, the tools, and the codegen
tooling) follows its own SemVer line, starting at **3.0.0** (this
project releases as the successor of the EHRbase 2.x line). Releases are
changelog-driven (`CHANGELOG.md`, Keep a Changelog 1.1.0) and published as
official releases (owner sign-off 2026-07-31); only an explicitly suffixed
tag (`vX.Y.Z-rc1`, ...) publishes as a pre-release.

The `openehr-*` **spec crates** are published on crates.io on their own
**independent SemVer line** (owner rulings 2026-08-04, issues #1886 + the
same-day correction: the package version is PERMANENTLY decoupled from the
vendored spec versions — it tracks this implementation's code and moves
freely with every fix and improvement, while the spec pins move only on a
re-vendoring; the crates never adopt a spec version as their package
version). The implemented spec version is a separate datum, per GENERATION
(owner ruling 2026-08-05, #1942: a multi-generation crate has no single
crate-level pin — a fixed one would contradict a configured non-current
generation): the generated crates carry an emitted `Generation` enum
(per-variant `spec_version()` — a `const fn`, so const contexts need no
constant — with derived `Default` marking the current generation, from the
codegen composition table); no version CONSTANT exists anywhere in them; the hand-written single-spec crates keep a literal
crate-level `SPEC_VERSION`. The crates release in lockstep: a bump bumps all
nine plus their internal version requirements, and the release pull request
makes that bump, never another pull request (#4555); the tree carries the
version crates.io publishes and the publish refuses one it does not (#7091). The step follows The Cargo Book,
"SemVer Compatibility", judged by `cargo-semver-checks` against crates.io
(`scripts/checks/semver.sh`, #5353): a compatible change takes the next
patch, a break the next minor at patch 0. The line leaves `0.0.z` for
`0.1.0` at its next publish (owner decision 2026-11-10, #5353), since every
`0.0.z` release is a break by the Cargo rule. Spec-crate releases never ride
the product version.

## Language and runtime

| Item | Pin |
|---|---|
| Rust toolchain | stable 1.100 (1.100.1) |
| MSRV | 1.99 |  <!-- the toolchain minus one: see the MSRV bump policy below -->
| Edition | 2024 |
| Cargo resolver | v3 |
| Fuzz toolchain | `nightly-2026-12-14` (rustc 1.102.0-nightly a27f10be2 2026-12-13) |  <!-- the `FUZZ_NIGHTLY` pin of .github/workflows/fuzz.yml, moved by toolchain-watcher.yml -->

The fuzz harnesses (`fuzz/`, their own workspace) build on a dated nightly,
because cargo-fuzz needs `-Zsanitizer`. The pin is the newest nightly that
builds every harness. nightly-2026-11-01 failed to compile `openehr-its` with
an E0391 query cycle ("computing when `DvDate` needs async drop"), which
nightly-2026-11-02 no longer raises (#4610). The toolchain watcher moves the
pin weekly to the newest nightly whose `cargo fuzz build` passes, so a nightly
that breaks the build is skipped and the pin stays on the last one that works.

The toolchain is the newest stable Rust release and the MSRV is the
toolchain minus one minor release, the rule every FerroHEALTH repository
follows; an MSRV is only ever raised.

MSRV bump policy (the documented policy the Cargo book asks for; an MSRV
change is "possibly-breaking", semver class `env-new-rust`,
https://doc.rust-lang.org/cargo/reference/semver.html#env-new-rust): when a
new stable release ships, `rust-toolchain.toml` moves to it and the workspace
`rust-version` to the release before it, with a `CHANGELOG.md` `### Changed`
entry; the declared MSRV is verified in CI by the `msrv` job (`cargo hack
check --rust-version`, the book's named tool), not just by
`clippy::incompatible_msrv`. Consumers can escape with
`cargo build --ignore-rust-version`.

## Database

| Item | Pin |
|---|---|
| PostgreSQL | 19 the default (19.0 or newer), 18 supported (18.0 or newer); CI runs the suite on both, `test (pg19)` on the CI image built from `postgres:19.0` and `test (pg18)` on `postgres:18.7@sha256:64c8b0d31e4ab6ea665e8426ea406a94bf52de3c05b3a4a8bf713704eefa9328`; the server refuses a server older than 18.0 at boot |
| Required extension | `btree_gist`, installed by the server at boot |

PostgreSQL is the only component in the stack with a meaningful version delta
(upstream EHRbase targets PG 15/16; we target PG 19 and support PG 18:
the one statement form 18 lacks, `INSERT ... ON CONFLICT DO SELECT`, has an
18 form chosen at connect, and the budgets gate on 19 alone, the 18 lane
reporting them to its job summary, FerroHEALTH's own design). PG 19 adds `wal_compression = on` choosing the best method,
full-page-image bytes in `pg_stat_wal` and `EXPLAIN (WAL)`, lz4 as the default
TOAST compression, all-visible marking by table scans, parallel autovacuum of
indexes, faster foreign-key checks, `NOT IN` to anti-join planning and JIT off
by default, on top of the PG 17 and PG 18 features. **See
`docs/postgres-features.md`** for the feature delta over PG 16 and where the
code uses each one. Minor releases are bugfix/security only (no new
features); pin the latest patch (19.0, 2026-11-19, the first PG 19 release; 18.7 on the 18 lane).

## FerroSMART and its example upstream providers

FerroEHR runs behind FerroSMART, the family's SMART App Launch 2.x
authorization server, in the overlays `docker-compose.ferrosmart.yml` and
`docker-compose.ferrosmart-keycloak.yml` or `docker-compose.ferrosmart-zitadel.yml`
(#5844, #5832), with Keycloak or ZITADEL upstream for login only. The
hospital scenario's CI job runs once per upstream (`deploy-probe-hospital`,
#5833), and behind Keycloak alone for a change of the viewer that leaves its
sign-in as it is. Every image is pinned by the digest of its release's multi-platform
index. The `zitadel` job of `.github/workflows/base-image-watcher.yml` reads
the two ZITADEL rows each week against the release zitadel/zitadel marks
Latest. The ZITADEL documentation and sources the overlay cites are vendored
at the same release (`scripts/vendor/zitadel-docs.sh`, `docs/specs/zitadel/`).
Bumping ZITADEL moves both rows, and the vendor script's tag, together.
The weekly `.github/workflows/pin-freshness.yml` reads the two FerroSMART rows,
and every other FerroHEALTH product image the compose files, the hosted
sandbox and the Helm chart pin, against that product's latest release and the
digest of its image index (`scripts/checks/pin-freshness.sh`), and files one
issue per image behind.

| Image | Pin | Licence |
|---|---|---|
| `ferrosmart` | `ghcr.io/ferrohealth/ferrosmart:0.25.0@sha256:a9e91289cbaccc80598b7156ae8b70cf4388f19b6a980671b7847857457190e9` | BUSL-1.1 (FerroHEALTH) |
| `ferrosmart-console` | `ghcr.io/ferrohealth/ferrosmart-console:0.25.0@sha256:4bc60ae70f275809a57cac7cfa39e7119b312fa47dfda2925b41221623a1e885` | BUSL-1.1 (FerroHEALTH), the pages FerroSMART sends the browser to; moves with the `ferrosmart` row |
| `keycloak` | `quay.io/keycloak/keycloak:26.8.3@sha256:d4b6ba7b426d96b94d4b47d631d6eaa435c86a4857785491522aec92c51bc222` | Apache-2.0, the pin of `docker-compose.keycloak.yml` |
| `zitadel` | `ghcr.io/zitadel/zitadel:v4.23.2@sha256:4faf6b9c782592d2292f608baa730b9f93d24bba0104d0eb77475e7f6be95323` | AGPL-3.0-only, run unmodified |
| `zitadel-login` | `ghcr.io/zitadel/zitadel-login:v4.23.2@sha256:a1fb209813750e6ca03b04d204c90c854d9b41ad3faa9951895ad9dc493873bf` | MIT (`apps/login/`) |

Caddy ends TLS in front of the viewer and the CDR (`docker-compose.caddy.yml`) and
of the CDR alone (`docker-compose.production.yml`).
 The `caddy` job of `.github/workflows/base-image-watcher.yml`
reads its row each week against the release caddyserver/caddy marks Latest.

| Image | Pin | Licence |
|---|---|---|
| `caddy` | `caddy:2.11.9-alpine@sha256:003a97808e781aa9f7e75cc2f43d34d461099031faf5e20faefb9f61126836f0` | Apache-2.0, the official image |

The ZITADEL and FerroSMART digests were resolved from `ghcr.io`, and the
Keycloak digest from `quay.io`, on 2026-12-23. FerroSMART's and ZITADEL's PostgreSQL is the `postgres:19.0`
digest the quickstart pins.

## openEHR specification matrix

There is no umbrella "openEHR Release" version; each component versions
independently. **The spec crates are generated from the vendored BMM
meta-model, so the version pins below are load-bearing** — they are the
actual codegen input, not just documentation.

**The development line:** FerroEHR follows the development line of the
openEHR specifications (owner decision 2026-12-21, #7825). Every openEHR
component is pinned to a commit on the master branch of its
`openEHR/specifications-*` repository, ahead of its latest official release,
which the "Latest official release" column records for reference. The one
exception is the ITS-XML v1-namespace bundle, a frozen lineage that master
does not carry. A pin moves by a re-vendor through the vendor scripts, never by
hand. That is safe by openEHR's own release strategy (see "Spec version
policy" below): within a major line every release is a compatible superset,
so a development pin accepts every valid older-minor instance. The ITS-REST,
ITS-XML, QUERY and TERM rows name the master commit the re-vendor #7829 sets;
until it merges, the vendored trees and their `PROVENANCE.md` name the
commit they hold.

| Component | Our pin | Latest official release | Upstream WIP | Notes |
|---|---|---|---|---|
| BASE (Foundation + Base Types) | **1.3.0** (pre-release generation; BMM and text @ `25169ab4` since 2026-12-21: SPECBASE-51 (schema revision 1.3.0.4) drops `Proper_interval`'s `Inv_not_point`, so a proper interval may have equal limits, and gives `Multiplicity_interval` the invariants `Lower_bounded` and `Lower_valid`, which the generated `v1_3` type enforces (the released 1.2.0, so `v1_2`, keeps its own text), and SPECPR-306 lists `TEMPLATE_ID` among the composite identifiers; before it, @ `8c3b8514` since 2026-12-07, SPECPR-184 documents the extended timezone form `±hh[:mm]` beside the compact `±hh[mm]` in `Iso8601_timezone` (a documentation string in the generated `v1_3` types; the parser already accepted both forms); before it, @ `93abaf9f` since 2026-10-26 — SPECBASE-42 `TEMPLATE_ID` documented as an HRID with its `is_hrid` and segment functions (a legacy free-text name stays valid, so the type stays a plain `String` record) and the bracketed `Interval.has` post-condition (already the implemented semantics); before it, SPECBASE-50 Artefact Identification, SPECBASE-49 the `Hrid` primitive (lowered to `String`), SPECBASE-35 `ARCHETYPE_ID.value: Hrid` with `Value_valid` over the two-form HRID grammar, enforced in `v1_3` with the namespaceless full-version relaxation of #3845 (upstream conflict #3844); before it, SPECBASE-48 invariants, SPECAM-82 CODE_PHRASE move, SPECPR-426/386/460) **+ 1.2.0 released, emitted side by side** (#1942: generation module `v1_2` beside the current `v1_3`) | 1.2.0 (09-Apr-2021) | 1.3.0 | generated → `openehr-base` (foundation + base types; `openehr-foundation` folded in) |
| RM (Reference Model) | **1.2.0** (development generation; BMM and text @ `96efa929` since 2026-12-21: SPECRM-121 (schema revision 1.2.0.4) adds the optional `EVALUATION.time_asserted: DV_DATE_TIME`, which the stable profile refuses (RM 1.1.0 has no such attribute), and SPECPR-274 says a legacy mapping carries the code's rubric with the `legacy conversion` purpose; before it, @ `86bdc8c0` since 2026-11-11, SPECPR-386 links the `DV_DURATION.magnitude` documentation to BASE `Iso8601_duration` (a documentation string in the generated `v1_2` types only) and SPECPR-392 corrects the `OBJECT_VERSION_ID` example and the `creating_system_id` wording in the change control text; before it, @ `09e481e9` since 2026-11-02 — `TRANSLATION_DETAILS.accreditaton` renamed `accreditation` in the retained ADL 1.4 resource package (schema revision 1.2.0.3; the released 1.1.0 BMM, so `v1_1`, keeps the typo); before it, @ `654296bb` since 2026-10-19 — SPECPR-453 typos, the TBD notes removed, and SPECRM-103 rewording the `INTERVAL_EVENT.time` documentation (a documentation-string change in the generated `v1_2` types only; `interval_start_time()` already computed time minus width)) **+ 1.1.0 released, emitted side by side** (#1942: generation module `v1_1` beside the current `v1_2`; RM 1.1.0's own BMM `includes` names `openehr_base_1.2.0`, so `v1_1` resolves against BASE `v1_2` — the released pairing. PIN-HONESTY CAVEAT: the published 1.1.0 BMM carries post-release content — ITEM_TAG/the tags package post-date the release per the amendment record (reported upstream, #2537; the in-repo stable-profile adjudication is #2538) — so `v1_1` is a faithful serialization of the FILE, not of the release TEXT) | 1.1.0 (29-Sep-2020) | dev | generated → `openehr-rm` |
| AM (Archetype Model) | **1.4 + 2.4.0** (1.4 released; 2.4.0 WIP generation; text and the AM 1.4.0 and 2.4.0 BMMs @ `522fdc1e`, 2026-12-07: SPECPR-512 makes `AUTHORED_ARCHETYPE.build_uid` optional (the generated `v2_4` field is `Option<Uuid>`, and an archetype without one carries none instead of the nil UUID), SPECPR-457 corrects the `rmcc` argument type, SPECPR-376 restores the AOM 1.4 `C_BOOLEAN` invariant `Binary_consistency`, SPECPR-240 and SPECPR-241 state that the flat form keeps an excluded node and that `/attr` and `attr` mean the same in a specialised archetype (both already the flattener's behaviour), SPECPR-184 widens the dADL timezone forms, SPECAM-83 the ADL 1.4 term conversion rule, and SPECPR-427, SPECPR-372, SPECPR-261, SPECPR-342, SPECAM-39 and SPECAM-99 are text and documentation strings; the AM 2.4.0 BMM becomes a component-repo overlay because the ITS-BMM pin carries neither model change; before it, @ `8de22a9c`, 2026-11-13: AOM 1.4 schema revision 1.4.0.3, in which SPECAM-109 gives `C_QUANTITY_ITEM` the optional `units_system` and `units_display_name` and SPECPR-515 makes `ARCHETYPE.uid` the `UUID` inherited from `AUTHORED_RESOURCE` (`AOM1.4/master03-archetype_package.adoc` §Machine Identifier; a non-UUID 1.4 header `uid` stays in `other_meta_data`), plus the SPECAM-107 conversion rules (`AOM2/master01-preface.adoc`), the SPECAM-111 meaning of cardinality `unique`, the SPECPR-277 rules example and the SPECAM-87 `use_archetype` body in the templates chapter, SPECPR-172 (a `C_STRING` constraint is a list of literal strings or one regular expression, never a mixture) and SPECPR-185 (AOM2 says "archetype" where it said "ADL archetype"); the OPT 1.4 XML half of SPECAM-109 waits on ITS-XML; before it, @ `15d7a358`, 2026-10-30: SPECAM-107 documents the ADL 1.4 convention for additional translators in `other_details["other_contributors"]`, mapped to `TRANSLATION_DETAILS.other_contributors` by a 1.4-to-2 converter, which the OPT 1.4 decomposition has nothing to apply to since it carries no translations; before it, @ `51aa07b2`, 2026-10-26: SPECAM-103 supersedes the AM Archetype Identification document by BASE Artefact Identification, editorial for the code (citations moved to `BASE/docs/artefact_identification/`); before it, the TBD notes removed and SPECPR-366's AOM2 text naming `AUTHORED_ARCHETYPE.build_uid` mandatory, which the generated `v2_4` type already is) | 2.3.0 (20-Mar-2024) | 2.4.0, **3.0.0** | generated → `openehr-am`, both majors side by side as the generation modules `v1_4` (ADL 1.4) + `v2_4` (ADL 2) — the spec-mandated dual-generation case |
| QUERY (AQL) | **1.2.0 development**: master @ `28575a39d` (2026-10-30: SPECQUERY-38 documents the version predicates and makes LATEST_VERSION the default of a VERSION class expression without a predicate) | 1.1.0 (14-May-2021) | 1.2.0 | `openehr-query`; grammar-driven (AqlLexer/Parser `.g4`), not BMM |
| LANG (BMM / ODIN / EL) | master snapshot beyond 1.0.0 (development toward 1.1.0; text @ `71ce9242`, 2026-12-21: SPECBASE-51 describes `Proper_interval` in the Expression Language as an interval whose limits may be equal, BMM unchanged; before it, @ `46406fe5`, 2026-11-02, the class tables re-rendered with bmm-publisher 0.13.0, BMM unchanged; before it, @ `f80763ab`, 2026-10-31: SPECLANG-18 fixes the JSON and YAML encoding of a cardinality interval, which the P_BMM JSON reader already followed, and SPECLANG-16 types the P_BMM class lists, `ancestor_defs` and `P_BMM_GENERIC_TYPE.generic_parameter_defs` as keyed `Hash` collections; the codegen reads the P_BMM BMM from `specifications-LANG` at the same commit, an overlay on the ITS-BMM `1c678406` copy (#4497)); **both extant BMM generations vendored** — the stable v2.x BMM (`openehr_lang_1.1.0.bmm.json`) and the v3 development line (`openehr_lang_1.1.0-bmm3.bmm.json`) | 1.0.0 (11-May-2020) | dev | `openehr-lang` — the ODIN + BMM reader that feeds codegen; pins are per generation. THREE BMM files are vendored: the released `openehr_lang_1.0.0.bmm.json` plus the two 1.1.0-line snapshots. The released 1.0.0 BMM emits the `v1_0` generation FAITHFULLY, defects verbatim (#1946, reversing the #1942 refusal — the file's defects: no `includes` at all, `BMM_CLASS`/`BMM_PACKAGE` lack `name`, an `org.openehr.lang.obsolete-elom` package; the defect class stays reported in upstream-report #1927). `v1_0` carries ONLY what Release-1.0.0 defines: the BMM model, the ODIN reader and an ODIN-only lexer over the release's own grammar set (`crates/openehr-lang/vendor/grammar/v1_0/`) — 1.0.0 EL is DEVELOPMENT prose with no grammar, BEL first appears in 1.1.0. **The two BMM generations are emitted side by side** (the second live dual-generation case beside AM's `v1_4`/`v2_4`): 18 class names occur in both files with materially different shapes, so both emit inside the ONE `v1_1` component-version generation module as sibling SPECIFICATION UNITS — the v2.x model (`bmm` + `bmm_persistence` + `beom`, on the prelude) and the BMM3 model (`bmm3`, full-path only). Upstream formalised the split in SPECLANG-14 (`LANG/docs/bmm3/master00-amendment_record.adoc`) and keeps v2.x as "the normative, tool-implemented version" (`LANG/docs/bmm/master01-preface.adoc` §History). The prelude carries the version's STABLE units only, per the published LANG index (BMM v2.x STABLE, "the form implemented by current tooling"; BMM3 PAUSED); `v1_1::bmm3` types are reachable by full module path |
| TERM (Terminology) | **3.1.0** (WIP generation; text, computable assets and BMM @ `cec544c9`, 2026-12-21: SPECPR-274 adds `legacy conversion` (673) to the `term_mapping_purpose` group in all five languages, BMM unchanged; before it, @ `fa5f6e7b`, 2026-11-01, the class tables re-rendered with bmm-publisher, assets and BMM unchanged; before it, @ `b2dd077d`, 2026-10-26: SPECTERM-36 restores `pt-pt` in the `languages` code set, adds `ro-md` and `ru-md` and names the replacement of each deprecated language code; before it, SPECTERM-31 adds `interoperability` (672) to the `term_mapping_purpose` group in all five languages; before it, amendment 3.1.4 / SPECPR-450 added properties 764 + 765 with their units and concepts 761–765 to the `property` group) | 3.0.0 (26-Jun-2023) | 3.1.0 | `openehr-term` — **hand-written** (BMM has only interface classes; bundle/assets/logic are not derivable) |
| PROC 2.0.0 draft (FerroHEALTH Task Planning) | **2.0.0-draft** (FerroTASK `main` @ `1f72fd74`, the worked examples @ `46743167`) | none (no openEHR status) | FerroTASK `docs/drafts/proc/` | generated → `openehr-proc` (`draft::proc_2_0`, the `draft` feature) by `emit-drafts` from the BMM vendored at `tools/openehr-codegen/vendor/drafts/proc/` by `scripts/vendor/ferrotask-drafts.sh`; resolves against BASE 1.3.0, RM 1.2.0 and the CDS 3.0.0 draft |
| CDS 3.0.0 draft (FerroHEALTH Decision Modules) | **3.0.0-draft** (FerroTASK `main` @ `1f72fd74`, the worked examples @ `46743167`) | none (no openEHR status) | FerroTASK `docs/drafts/cds/` | generated → `openehr-cds` (`draft::cds_3_0`, the `draft` feature) by `emit-drafts` from the BMM vendored at `tools/openehr-codegen/vendor/drafts/cds/` by `scripts/vendor/ferrotask-drafts.sh`; resolves against BASE 1.3.0 and RM 1.2.0 |
| ITS-XML (XSDs) | **both published lineages vendored**: the v2 namespace (`…/v2`, TRIAL upstream) at master @ `0a627802a` (2026-12-18: SPECPR-492, SPECPR-432, SPECPR-47, SPECPR-340 with SPECITS-101, SPECAM-109 and SPECPR-516 past tag `Release-2.0.0v2`) + the v1 namespace (`…/v1`, the STABLE bundle) at tag `Release-1.0.2v2` @ `f7a93777`, a frozen lineage that master does not carry | 2.0.0 TRIAL (26-Apr-2021) | 2.1.0 | canonical XML in `openehr-its`, one generated codec for both (the lineages differ only in the root `xmlns`); bundles at `crates/openehr-its/schemas/xml/`. **Served wire = v2 by default, v1 on request** (owner ruling 2026-08-03, issue #1666 — the v1 bundle cannot describe 50 RM 1.2.0 classes the server emits; the conformance instrument leaves the lineage open as its `xml-namespace` option): a client selects the lineage with the `version` media-type parameter on `application/xml` — our own extension, no openEHR spec governs namespace selection on the REST wire. OPT 1.4 template XML is always v1. |
| ITS-REST (REST API) | **1.2.0 development**: master @ `72a575048` (2026-12-18: SPECPR-305, SPECPR-428, SPECPR-470, SPECPR-488, SPECPR-392, SPECPR-526 and SPECPR-548 past tag `Release-1.1.0`) | 1.1.0 (19-Jul-2026) | 1.2.0 | policy: single version, the master of `specifications-ITS-REST`; spec text at `docs/specs/openehr/ITS-REST/` and the OAS at `crates/openehr-its/vendor/rest-oas/` are the **same commit**. Each API keeps the lifecycle the pinned text marks it with; all 7 API groups vendored |
| ITS-JSON (JSON Schemas) | development: schemas and docs text @ `14387ce9` (2026-10-14; the schemas are byte-identical to the earlier `5acae056` pin, and `scripts/vendor/codegen-inputs.sh` refuses the two pins drifting apart) | (1.0.0 itself still WIP) | dev | validation oracle for the fidelity gate; `openehr_rm_1.1.0_all.json` vendored at `crates/openehr-its/schemas/json/` |
| ITS-BMM (BMM meta-model, JSON) | `1c678406` + six component-repo overlays | per-schema | — | **the codegen input**; vendored `*.bmm.json` at `tools/openehr-codegen/vendor/bmm/` with provenance, fetched by `scripts/vendor/codegen-inputs.sh`. Overlays pending ITS-BMM republication: BASE 1.3.0 json from `specifications-BASE` @ `25169ab4`, RM 1.2.0 json from `specifications-RM` @ `96efa929`, AM 1.4.0 and 2.4.0 json from `specifications-AM` @ `522fdc1e`, TERM 3.1.0 json from `specifications-TERM` @ `cec544c9`, LANG 1.1.0 json from `specifications-LANG` @ `71ce9242` — see that PROVENANCE.md |
| CNF (Conformance) | master snapshot @ `239dfb4e` (2026-10-14) | 1.0.0 | dev | vendored spec text + CNF test schedule (the conformance oracle) |

**Spec text vendored in-repo:** the normative documentation for every
component above — plus SM (platform service model / SDT, reference only, not an oracle) and **CNF (the
conformance guide + Platform Conformance Test Schedule + Robot suite)** — is
vendored at `docs/specs/openehr/` by `scripts/vendor/spec-docs.sh`, pinned to
these same versions (exact commits in each component's `PROVENANCE.md` and in
the script). It is the read/conformance oracle; codegen still consumes only
`tools/openehr-codegen/vendor/**`, `crates/openehr-its/schemas/**` and
`crates/openehr-its/vendor/rest-oas/`, which `scripts/vendor/codegen-inputs.sh`
fetches at their own pins (`--check` reproduces the committed trees byte for
byte). A BMM overlay and its `docs/specs/openehr/<C>/computable/BMM/` twin stay
byte-identical.

## Conformance instrument

The acceptance instrument is [Veredictum](https://github.com/Vernum-Projecten/Veredictum),
an independent Apache-2.0 project (split from this repository, #2789/#2811).
Its pin lives in EXACTLY one place, `scripts/lib/veredictum.sh`: the
release (`VEREDICTUM_VERSION`) and the digest of its release image
(`VEREDICTUM_IMAGE`), which `scripts/conformance.sh` runs `validate`, `test`
and `export` in, beside the tag the measured lanes check out for its `perf/`
tree. This file records no copy of it, per the never-copy-a-pin rule this file
opens with. Bumping the instrument moves the version and the digest together,
plus a fresh `bash scripts/conformance.sh` acceptance run.

## Spec version policy (owner rulings 2026-07-20, 2026-08-05 and 2026-12-21)

Grounded in the official openEHR release strategy
(specifications.openehr.org/governance/release_strategy, read 2026-07-20):
patch = "error corrections and minor additions that do not change the
semantics"; minor = "significant additions that do not change the semantics
of the existing part of the release"; major = "changes to the semantics or
large changes", incompatible and "most likely requiring software upgrade and
possibly data migration".

- **Every component follows the development line: the master of its
  specifications repository (owner decision 2026-12-21, #7825).** A change
  merged on master is adopted at the next re-vendor, which the spec-update
  watcher prompts by listing the delta on the component's rolling issue; a
  release tag needs no adoption of its own, because the master pin already
  carries it or the next re-vendor reaches it. A form the pinned text
  deprecates is enforced at the deprecation's strength: accepted, with a
  Warning-severity finding naming the preferred form.
- **TWO generations per BASE/RM/LANG component — the released one and the
  development one, both emitted, selected at the application level (owner
  ruling 2026-08-05, issue #1936; this supersedes the 2026-07-20 single-pin
  rule for those components).** The development pins are pre-release
  generations, so a deployment must be able to run on RELEASED spec text:
  every future re-vendor keeps the previous generation emitted and
  selectable, and dropping a generation is an owner decision, never a bump
  side effect. Selection is the ONE coupled `spec_profile` configuration key
  (`development` = RM 1.2.0 + BASE 1.3.0, the default;
  `stable` = RM 1.1.0 + BASE 1.2.0) — per-component free choice
  is rejected because the generations are modelled against each other
  (RM 1.1.0's own BMM `includes` names BASE 1.2.0), so incoherent
  combinations stay unrepresentable. Runtime behaviour: one typed core on
  the development generations (within-major supersets make every
  stable-generation instance valid there); the profile is the ACCEPTANCE
  boundary — surface the released generation does not define is a typed,
  profile-naming refusal (the AQL planning gate), and the exact model
  delta between the RM and BASE generation sets — the two profile-coupled
  components whose types can appear in stored or served content — is
  MACHINE-PINNED (`profile_generation_delta_is_pinned`, the emitter
  invariants), so a re-vendor that changes it fails until the boundary is
  extended. The LANG generations are deliberately OUTSIDE that pin (#2390):
  LANG types are code-generation input only — the application binds nothing
  but the `openehr_lang::Generation` token — so no LANG delta entry can
  change what the boundary accepts or serves, and the `v1_1` generation's
  side-by-side `bmm`/`bmm3` specification units (18 class names in both,
  materially different shapes) make a name-keyed cross-generation diff
  ill-defined by construction.
  Direction contract: `stable → development` is always safe (minor releases
  are additive); `development → stable` is supported only for data that
  never used development-only constructs — anything else is refused loudly
  at read, never silently down-converted. The mechanism is a **commit-time
  stamp read at serve time**: every accepted commit records in
  `version.stable_compatible` whether the RELEASED generation's own reader
  can express the body (`true` by construction under `stable`; the extra
  in-memory parse runs only under `development`), and the one seam every
  stored version body leaves storage through
  (`ferroehr::versioning::read::version_read`) refuses a `false`-stamped
  version under the `stable` profile with a `409` naming the profile, the
  version and the remedy. A `NULL` stamp — a row committed before the column
  existed, or written by a verbatim-replay path (EHR-Extract import, archive
  load) — is assessed on the fly at read, with no write-back. **AQL takes the
  same stamp wherever it serves a version BODY**: a whole-object (or subtree)
  projection is gated at RESULT ASSEMBLY, so a page reaching a version the
  released generations cannot express refuses the whole query with that same
  `409` naming the version — never a row silently elided from the result set,
  which the `RESULT_SET` has no per-row diagnostic channel to explain. Leaf
  projections over the identical rows stay UNGATED: they serve data values, not
  version bodies, over paths the planning gate has already bounded to the
  released generation's declared surface. Under `development` the assembly gate
  costs nothing — it returns before it touches the database. No openEHR spec
  governs runtime version selection — our own design/extension.
- **One pin for TERM, QUERY, ITS-REST and ITS-XML**, the development master
  (the components the 2026-08-05 ruling did not touch): within a major line
  every release is a compatible superset, so the development pin accepts
  every valid older-minor instance. Proven in practice: the fidelity gate validates our
  canonical wire against the 1.1.0-era ITS-JSON schema while the types are
  RM 1.2.0-generation, and stock-EHRbase's RM 1.1.0-era wire round-trips
  the corpus.
- **Across major boundaries, dual generations are decided per component when
  a major actually releases.** There are two live cases, both mandated by
  upstream keeping two generations side by side:
  - **AM** — the BASE Architecture Overview
    (`master05-package_structure.adoc`) mandates ADL 1.4 and ADL 2
    "maintained side by side", and `openehr-am` ships both as
    `v1_4`/`v2_4`. A future major (AM 3.0.0 is in WIP upstream) gets the same
    treatment only if the ecosystem runs both generations; otherwise
    cutover.
  - **LANG's BMM** — upstream formalised the v2/v3 split in SPECLANG-14
    (`LANG/docs/bmm3/master00-amendment_record.adoc`), publishes the two as
    separate specifications, and keeps v2.x as "the normative,
    tool-implemented version" (`LANG/docs/bmm/master01-preface.adoc`
    §History) while the v3 line adds the expression/statement meta-model. The
    two are vendored as separate BMM files and emitted as sibling
    SPECIFICATION UNITS inside the one `v1_1` component-version generation —
    the v2.x packages (`bmm` + `bmm_persistence` + `beom`) beside the BMM3
    package (`bmm3`) — because 18 class names occur in both with materially
    different attribute sets, so merging them into one class map would
    discard one unit's shapes. The prelude carries the version's STABLE
    units only (BMM3 is PAUSED upstream; in-repo hold record #1920) —
    `v1_1::bmm3` types are reached by full module path.
- **ITS-REST is single-version: the master of `specifications-ITS-REST`**,
  with no legacy REST surface and no second API version. The spec-update
  watcher lists every commit past the pin on the component's rolling issue,
  and the spec-release watcher reports a release tag past the pinned version.
- **ITS-XML is the one place a lineage is negotiated, and it is not a second
  generation** (owner ruling 2026-07-28). The `Release-2.0.0` restructure
  changed the schemas' target namespace, and every element name and `xsi:type`
  a document uses is spelled identically in both lineages, so there is exactly
  ONE generated codec: the two bundles merge into one emission closure and the
  lineage is a serialize-time choice of root `xmlns`. Upstream marks 2.0.0
  TRIAL while directing stable consumers to `Release-1.0.2`. **The two bundles
  are NOT interchangeable as validators, though** (corrected 2026-08-02): the
  same release also re-packaged the schemas per component and per RM release,
  and the flat `Release-1.0.2v2` bundle was never re-issued against a newer RM
  — it declares no `Ehr.xsd`/`Demographic.xsd` (50 concrete RM 1.2.0 classes
  absent) and omits 23 attributes on 17 more, `FOLDER.details` among them. So
  a correct RM 1.2.0 document can be invalid against the v1 schemas and valid
  against the v2 ones. That is a bundle-content fact, not a second generation:
  no second model, crate module, or impl set exists. The sweep is pinned by
  `crates/openehr-its/tests/it/xml_xsd_validity.rs`. The conformance
  instrument leaves the lineage open as its `xml-namespace` option
  (`catalogue/capabilities.yaml`), and the party statement selects the
  `xml-namespace-v2` arm.
  The CDR serves v2 by default (owner ruling 2026-08-03, issue #1666: the
  default a schema-validating client receives must actually validate this
  server's RM 1.2.0 output, and only the v2 bundle can — correctness over the
  STABLE label) and v1 when a request asks for it via the `version`
  media-type parameter on `application/xml`. That parameter is our own extension — no openEHR spec
  governs namespace selection on the REST wire — and it is not the
  dual-generation exception the AM rule above describes, because no second
  model, crate module, or impl set exists.
- The acceptance instrument is the openEHR CNF conformance schedule, **not**
  an EHRbase parity harness; EHRbase is prior art. Stock EHRbase/`archie`
  emits an RM 1.1.0-era wire format — compatible under this policy, and the
  fidelity gate is where any divergence surfaces.

## EHRbase reference point

This is a fork; its import point is recorded so provenance is unambiguous:

| Item | Value |
|---|---|
| Original reasoning authored against | EHRbase v2.31.0 |
| Tree actually imported at (Phase 0) | EHRbase v2.33.0 |
| Enterprise-capability prior art | upstream EHRbase tag v0.32.0 (last pre-v2) |
| How the import is recorded | the root commit of `main`, `Import: EHRbase as the fork point` |

The original design reasoning was authored against v2.31.0. By the time this
fork's Phase 0 reorganization ran, upstream had advanced to v2.33.0, and that
is the tree actually imported into the Cargo workspace. EHRbase v2.33.0 is the
*prior-art* reference, consulted via its upstream repo — never an in-tree copy
and never a parity oracle (acceptance is the openEHR CNF suite).

The inherited commit history is not part of `main`. `main` begins at a single
labelled import commit carrying the imported tree, and every commit after it is
this project's own work (history rewritten 2026-08-31, issue #2962). The
upstream commit history that produced the imported tree stays reachable in this
repository through the release tags `v3.0.0` and later, whose ancestry predates
that rewrite, so the provenance remains checkable first-hand rather than only
asserted here.

Work on enterprise capabilities not yet built (the plugin system and peers)
may consult the upstream EHRbase v0.32.0 tag — the last release before the
v1→v2 architectural break — read-only, in the public upstream repository.
Everything built ships as our own design, with the openEHR specifications as
the only authority.

## Rust dependency pins

The authoritative, fully-pinned third-party Rust dependency set lives in the
root `Cargo.toml` under `[workspace.dependencies]`. `CLAUDE.md` carries a
categorized narrative summary for orientation. On any discrepancy between this
file, `CLAUDE.md`, and the manifest, **the manifest wins**. Add a dependency to
a crate with `dep.workspace = true`; do not hand-pin a version at the crate
level.

The viewer's component library, `@ferrohealth/ui` (FerroUI), is pinned exactly
in `app/ferroehr-viewer/package.json` (`0.34.5`), and the agent kit's rules,
skills and hooks are copied verbatim from FerroUI's commit `c468567d4`; the
viewer moves to a new FerroUI release in a change of its own. Its framework,
`laravel-rust`, is pinned `=0.6.0` in the viewer's `Cargo.toml`.

## CI tools

The CI tools a workflow installs (zizmor, actionlint, shellcheck and the
cargo tools) are pinned in the workflow step that runs them. The clone
detector of `scripts/checks/duplication.sh` (#4454) also runs on a developer
machine, so its pins live here and the guard reads them from this table:
the release, the official image of that release by digest, and the sha256 of
each release archive `scripts/checks/duplication.sh --install` fetches into
`target/tools/` for a machine with neither the binary on `PATH` nor docker
or podman. The guard refuses a binary that answers another version. Bumping
jscpd moves every row together, plus a fresh `--update` of the count when
the new release counts differently.

| Tool | Pin | Read by |
|---|---|---|
| `jscpd` | `5.4.2` (release v5.4.2 of github.com/kucherenko/jscpd, 2026-10-20) | `scripts/checks/duplication.sh` |
| `jscpd image` | `ghcr.io/kucherenko/jscpd:5.4.2@sha256:112bc771493f25ec412ebf61bef738dc1fbe80d3793090e6a5eeac827ef0ee79` | `scripts/checks/duplication.sh` (docker, podman) |
| `jscpd darwin-arm64` | `b51d22d7c7610d27d8fd022577021ff3266a10f13295a2e545a8b8e126133a88` (`jscpd-darwin-arm64.tar.gz`) | `scripts/checks/duplication.sh --install` |
| `jscpd darwin-x64` | `ae8d24aba2719df7682b1bb2c5021ab096116b8240c45fdae88654fc1ff36b17` (`jscpd-darwin-x64.tar.gz`) | `scripts/checks/duplication.sh --install` |
| `jscpd linux-x64` | `5f18a6b70b4210782fc3c401c780ba994a2777249cd44d97d6fa460f6fff4570` (`jscpd-linux-x64-musl.tar.gz`) | `scripts/checks/duplication.sh --install` |
| `jscpd linux-arm64` | `3635d652ae08ae10bfbc6821bfa8ac14080101f317fb5f45f4b590d5d32b9339` (`jscpd-linux-arm64-musl.tar.gz`) | `scripts/checks/duplication.sh --install` |

The archive sums are the `checksums.txt` of release v5.4.2, read on
2026-10-31.

The performance gate's measuring tool, `ferrohealth-perf` (FerroSYS #249),
runs in CI and on a developer machine too, so its pin lives here and
`scripts/perf/gate.sh` reads it: `install` builds exactly this version into
`target/tools/perf/`, and the gate refuses a binary that answers another.

| Tool | Pin | Read by |
|---|---|---|
| `ferrohealth-perf` | `0.32.0` (crates.io, 2026-12-14) | `scripts/perf/gate.sh`, and through it `scripts/perf/capacity.sh` |
| `ferrohealth-openpgp-pq` | `0.1.0` (crates.io, 2026-11-25) | `scripts/sop.sh`, which installs its `ferrohealth-sop` for the deploy probes and the perf gate |

The cdr-benchmark campaign (`scripts/perf/cdr-benchmark.sh`, #7157) runs
cdr-benchmark, which publishes no release binary and lives in a private
repository of Cadasto (`install` needs read access to it): `install` builds
the pinned tag with that repository's own container toolchain into
`target/tools/cdr-benchmark/`, checks the tag is the pinned commit, and the
driver refuses a binary built from another pin. Its `compare` subcommand runs
EHRbase 2.40.0 beside FerroEHR (#7551) from the images
`docker/cdr-benchmark-ehrbase.yml` pins by index digest, the FerroTASK
mirror of `docker.io/ehrbase/ehrbase` 2.40.0 and
`docker.io/ehrbase/ehrbase-v2-postgres` 16.2.

| Tool | Pin | Read by |
|---|---|---|
| `cdr-benchmark` | `v0.24.0` (commit `41b7c8bfa33ca37dd31558a86c50b7b230fd6018`, github.com/Cadasto/cdr-benchmark, 2026-12-06) | `scripts/perf/cdr-benchmark.sh` |

The SemVer judge of the published `openehr-*` crates (#5353) runs on a pull
request, in the merge queue, in the release plan and on a developer machine,
so its pin lives here too: `scripts/checks/semver.sh --pin` reads it, CI
installs that version through `taiki-e/install-action`, and the judge refuses
an installed binary that answers another. FerroBRIDGE, FerroSYS, FerroSMART and
FerroAUDIT pin the same release. cargo-semver-checks does not catch a changed
type (its README, v0.51.0), so the judge also diffs each crate's public items
with `cargo-public-api` (#6998). That tool builds rustdoc JSON on the fuzz
nightly pinned above, and its README's compatibility matrix gives 0.52.x
`nightly-2025-11-22` and later. It publishes no release binary, so
`semver.sh --install-public-api` builds the pinned version with
`cargo install --locked`.

| Tool | Pin | Read by |
|---|---|---|
| `cargo-semver-checks` | `0.51.0` (crates.io) | `scripts/checks/semver.sh` |
| `cargo-public-api` | `0.52.0` (crates.io, 2026-05-25) | `scripts/checks/semver.sh`, which installs it with `--install-public-api` |

## Family scripts

Scripts another FerroHEALTH repository owns, vendored here verbatim
(FerroHEALTH/FerroSYS#584). A row pins a copy to its master: the repository
that holds the master at the same path, the master commit, and the sha256 of
the file there; a path ending in `/` pins every file of that directory
through one digest. CI runs `scripts/checks/family-scripts.sh --check`,
which fails when a copy's sha256 differs from its pin, and
`scripts/checks/pin-freshness.sh` reports a pin behind its master's newest
commit as stale. Never fix a copy in place: fix the master, then run
`scripts/checks/family-scripts.sh` to re-vendor every pinned copy and move
its pin.

| Script | Master | Pin |
|---|---|---|
| `scripts/checks/badge-logos/` | `FerroHEALTH/FerroSMART` | commit `0203d3fa8ac33fca5d1e3874550cfd2d22480ae1`, sha256 `2043758345e2057796c3b91ee351fa6aa57d6712fbe6b0c1927e0802a85cf919` |
| `scripts/checks/family-scripts.sh` | `FerroHEALTH/FerroSYS` | commit `99904d7ee58189b9ebe5125e692ceb75fc64eb26`, sha256 `8afedc093f3d50f1c1a63b3f9bf00d90b9da3d2b6034014ce39200ebc160cae2` |
