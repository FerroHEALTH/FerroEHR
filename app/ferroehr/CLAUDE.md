# `ferroehr` — the platform library

**The draft openEHR packages are not here.** The draft access log and access
control (`org.openehr.rm.access_log`, `org.openehr.rm.access_control` 0.1.0,
our change proposals) are generated into `openehr-rm` under
`openehr_rm::draft`, behind its `draft` feature, which this crate enables;
their class invariants sit beside them (`openehr_rm::draft::invariants`,
`openehr_rm::draft::access_log::invariants`,
`openehr_rm::draft::access_control::invariants`), and so do the groups of
the draft `openehr_access` terminology (with the HL7 codes some terms are)
those invariants, the access evaluator, the write checks and the access log
read
(`openehr_rm::draft::access_control::terminology`). Generated openEHR types
never live in an application crate (owner decision 2026-11-13, #5540): the
service logic over them stays here and names them by full path.

The application core (five app crates, zero re-exports). Top-level modules
(`src/lib.rs`): `service` (the service layer), `storage`, `aql` (the query
engine), `versioning` (change control + VERSION `signature` signing),
`validation`, `templates`, `db` (sqlx pools + migrations), `config` (the full
`ferroehr.toml` tree), `telemetry`, `memory` (the weights each in-memory copy
and cache reports its bytes by, #5926), `system_log` (IHE ATNA, including the
scheduled hash-chain check `chain_check`), `support` (the release's support
period, embedded from the changelog by `build.rs`), `privacy`,
`party_binding` (the local party source
of the login binding: the binding side table derived in each party commit
with its selector unique indexes, the protection of the parties it relies on
judged in that commit (`protect`), the first fill and refill under the
mapping's digest with the replica leases (`fill`), and the
`ferrohealth-smart` `PartySource` over it, no cache; the mapping's
configuration is `config::binding::person`; `policy` recognises the policy
parties by archetype and carries their default definitions from
`assets/definitions/policy/`, and `shipped` carries the default demographic
definitions of `deploy/definitions/` and the ids the default mapping names;
`service::demographic::default_definitions` seeds both sets at boot when
absent; `grants` derives the client identifiers of any `ACTOR` and the
operations of the `openehr_access` terminology coded in any `ROLE`'s
capability credentials into the side table in each commit, never by
archetype, refuses an operation above `[authz.grants] allowed` or a grant
without its terms, holds each client's acts-for provider, and keeps them in
memory per replica (`LiveGrants`, invalidated through `NOTIFY`) for
`Capabilities::current()`, which decides a system client's commits
(`versioning::system`), imports and exports (`service::message::import_policy`)),
`origins` (the
`[origins]` register of recognised data origins, EHDS Annex II 3.4),
`policy_register` (the operational-policy admin registers: the audit category
map and the access delay, versioned in the clinical
`policy_register` table, held in memory and read again when `listen::Listened`
says a write notified, each listener on a connection of its own),
`instance` (each running instance's signing key fingerprint and
configuration digest in `clinical.instance`, compared at start and every
30 seconds, #5589),
`licence`, `ids`, `extensions`, `banner`, `decommission` (the `ferroehr db
erase` operation: blobs first, then `db::erase_schema` drops every schema,
behind a confirmation naming the instance and the `db::erase_fence` refusal
while another session is connected), `manufacturer` (the one source of
the manufacturer every surface names; the viewer compiles this file through
`#[path]`, so it stays dependency-free but for `serde`), `served_vocabulary`
(the deployment gap codes and OpenAPI family slugs the viewer names; also
compiled by the viewer through `#[path]`, so it depends on nothing), `report` (the
redacted deployment report `ferroehr report` writes), `usage_report` (FerroEHR's part of
the installation report `ferrohealth-usage-report` sends to FerroPULSE: the
status, the route groups of the latency window the request log fills, the
preview, and the crate's state store over the clinical pool for the
cross-replica claims). Hand-written idiomatic Rust of our own design on the
generated `openehr-*` crates. The binary lives in `app/ferroehr-server`; the REST
adapter (`ferroehr-rest`) depends on this crate and calls the concrete
`FerroEhrService` directly. **Zero re-exports: every import names its defining
module.**

- **Service layer = one module per domain area, concrete methods, no trait
  catalog** (`service::{ehr, definition, demographic, query, validity, admin,
  ehr_index, terminology, message}`, plus `linkage` and the support modules
  `committer`, `version_update`, `status`, `response`, `list`, `error`,
  `platform_service`). Our own design: no openEHR specification governs a
  CDR's inside, and no identifier or doc comment is named for the openEHR
  Service Model, which FerroEHR never cites.
- **Spec first:** every spec-facing behaviour (versioning/change-control,
  validation, AQL semantics) is implemented from the vendored text under
  `docs/specs/openehr/` (`/spec-lookup`) — never from memory or EHRbase
  behaviour. Cite spec file + section in comments; the only citable references
  are the vendored specs and official external docs — NEVER an internal doc.
- **Comments are lean and current** (owner rule, 2026-11-23): write one only
  where the code cannot speak, for a spec citation, a non-obvious why or a
  constraint. Most items need one summary line or none. A comment never
  describes the old way, past figures or how the code got here; when code
  changes, rewrite its comment whole. History belongs in the PR and in git
  (`.claude/rules/comments.md`).
- **Storage is greenfield PG19, second generation:** an APPEND-ONLY `version`
  table (no validity interval, no close-out statement — validity is derived
  from `committed_at`; a version whose content equals the preceding tip's
  shares that tip's node rows through `content_sys_version`, so every
  version-to-node join reads the stored `content_key`,
  never `sys_version`, #4415, and a `LATEST_VERSION` read the head's
  `trunk_head_content_key`, #4944), one mutable `vo_head` row per versioned object whose
  updated columns are in NO index so the per-commit UPDATE is heap-only, and
  one `node` table (nested-set interval index, canonical JSON fragments — no
  aliasing, no synthetic fields — of which a row stores only what its columns
  do not hold: `storage::slim` writes it, typed ELEMENT value columns hold the
  common value shapes, the header columns `rm_version`, `language` and
  `encoding` hold a row's archetype header and codes (the root's with its
  version's `template_id`), the markers `origin_compact`, `time_compact`,
  `party_self` and `uid_derived` say which key a row left out beyond those
  (`storage::compact`, generation 5), and every reader goes through `ext.node_fragment` or the
  AQL emitter's `fragment_source`, never bare `node.data`; a root row is read
  with its `version` row, which its uid and template come back from). `version`, `node` and `vo_attestation` are
  partitioned `BY LIST (tier)` with `hot`/`cold` partitions, so archiving is
  `UPDATE … SET tier = 'cold'`: `vo_attestation`'s foreign key carries its rows
  across with `ON UPDATE CASCADE`, and `node`, which has no foreign key
  (#5969), is moved and deleted by name in the same statement as its versions; there are no mirror tables and no `*_all`
  views. `LATEST_VERSION` is `vo_head.trunk_head_sys_version`, `ALL_VERSIONS`
  is `version` unfiltered. Every write emits contribution + commit audit in the
  same transaction. Change-control semantics are implemented against RM common
  master06 (`RM/docs/common/master06-change_control_package.adoc`) — do not
  regress them casually.
- **Two pseudonymisation domains, one set of storage code:** the `clinical`
  and `party` schemas carry the same change-control and node relations, both
  RENDERED FROM ONE DDL TEMPLATE (`migrations/templates/*.sql.in` +
  `storage::ddl_template`, whose tests regenerate the committed files and
  refuse any drift), and the ONLY thing that selects a domain is the pool's
  `search_path` (`db::connect_domain`,
  `FerroEhrService::demographic_pool`). Never schema-qualify a domain relation
  in SQL; `service::demographic/**` and the party-scoped `service::admin` paths
  take `demographic_pool`, everything else takes `pool`. Which EHR belongs to
  which subject is the `ehr` table's subject columns, and `service::linkage`
  holds the crossings between the two domains with their access records.
  `db::verify_domain_isolation` is the boot gate over every runtime role
  (`ferroehr_clinical`/`_reader`, `ferroehr_party`/`_reader`).
- **One pool and one DSN per domain** (`db/domain.rs`): `[storage.<domain>]`
  carries `url`/`url_file` for `clinical`, `party` and `audit`, each
  defaulting to `[db].url`, and `db::connect_domains` opens the three
  (`db::DomainPools`). Preparation is per DATABASE, on that database's migration
  credential (`[db].migrate_url`, or `[storage.migrate.<domain>]` for a database
  of its own): the `ext` set, then each resident domain's set. No statement
  ever names two domains' relations; `tests/it/one_schema_per_statement.rs`
  refuses one that does.
- **AQL engine** (`src/aql/`): typed IR over the BMM-generated RM model, lowered
  via `sea-query`; every unsupported construct is a typed reject, never a silent
  wrong answer. Rules: `.claude/rules/aql-engine.md`.
- **The instance is single-tenant.** No relation carries a `tenant_id`, no row
  policy scopes a read, and no session GUC is stamped: isolation between
  organisations is a deployment property. openEHR puts multi-tenancy at the
  layer that hosts several logical EHR systems, not inside one (BASE
  `architecture_overview/master06-design_of_the_ehr.adoc` §The EHR System).
- **SQL:** `sqlx` + `sea-query` (never sea-orm); migrations only via
  `sqlx migrate add --sequential`, and **append-only once shipped** (owner
  rulings 2026-09-09 and 2026-09-15): never edit, rename or delete a migration
  that is in a release (the latest `vX.Y.Z` tag), because sqlx checksums each
  applied file and an edit locks every installation out of its database at
  boot; a file in no release yet is fixed in place, never papered over. For a
  shipped file a schema change is a NEW file.
  Rules: `.claude/rules/sqlx-conventions.md`.
- **System log** (`src/system_log/`): every record of a request is written
  in one transaction before the response (`AuditSender::record`, a failure
  is a `503`), with memoized subject resolution: an access-log entry once,
  into `audit.access_log_entry`, and a system record into the intake; the
  chainer (`sender/chainer.rs`) moves the access log's frontier, releases
  held records, links the system intake into the system chain (any replica
  under the head's `SKIP LOCKED` lock) and seals, and syslog and the FHIR
  Feed deliver from the store's outboxes (#5747, #5745, #6242).
  The EHDS access record, the categories, the classification, the retention
  floor and the emergency mark come from `ehds-logging`; the BALP and DICOM
  renderings and the delivery come from `ihe-atna` (FerroAUDIT, pinned
  exactly): syslog frames through its `Spool` and `Forwarder`, the FHIR Feed
  through a `Forwarder` over the store's `Outbox` (`feed.rs`). Never re-implement what those crates hold: a
  missing field or shape is a FerroAUDIT issue, not local code.
- **Access log** (`src/access_log/`, #5121): `store` keeps each draft
  `ACCESS_LOG_ENTRY` once, in `audit.access_log_entry`, as its RFC 8785
  canonical form with its content digest, apart from the `audit_event`
  records (#5573, #5968); `audit.access_log_record` is the view of the
  entries no write still holds, which every reader reads; `frontier` and
  `seal` seal windows of entries up to the frontier, each seal following
  the one before (#6242); the writer renders each entry's ITI-81 search
  tokens and the intake stores them on the entry's row, which carries the
  search indexes, so every committed entry is searchable from its commit and
  the frontier round only merges the GIN pending list (#7552); and
  an entry changes only by its replacement with its own tombstone, which
  empties the ITI-81 index columns on the same row (one row per entry,
  `access_log_search` is their view, #5784); every reader of an entry goes
  through `audit.access_log_document` (`store::document!`), never a join of
  its parts of its own. Never
  write a search column: it is read from the content. `checkpoint` signs
  each seal with the version-signing keyring and verifies the windows
  (`seal::verify_windows`); `system_log::seal` seals the system chain the
  same way; `transfer` exports one EHR's log as a bundle signed whole and
  imports one, and `chain` holds what a checkpoint or a bundle fails and
  the records digest a bundle is verified by; a tombstone verifies by its
  recorded content digest (#5129, #6242).
  `view` is the one owner of what the subject view withholds: the JSON
  reduction and `subject_withholds` for a path both read its lists, and AQL
  over `ACCESS_LOG_ENTRY` (`aql::access_log`, #5131) reads its columns out of
  `view_of` and never redacts a second way.
- **Access evaluator** (`src/access_eval/`, #5513): `procedure::decide` is
  the one decision procedure over the subject's directives, the caller's
  facts and the access policy, a pure function whose `Verdict` is an ordered
  list of rules over an EHR's data (`scope::Pred`). `condition` holds the
  running request's evaluator (task-local) and a query's `AccessCondition`,
  which `aql::sql::access` renders as SQL; `storage::access_facts` judges an
  object where it leaves the store. Never decide access anywhere else, and
  never read a directive, label or policy fact outside these modules: a
  second reading drifts from the first.
- **Consume `openehr-*` types directly** — never re-model the RM or re-serialize;
  canonical JSON/XML goes through `openehr-its`.
- DB tests take their database from the shared harness — `testkit::db()`
  (`tools/testkit`; template-clone per test). Never start a per-test PG container
  or run migrations in a test. Cluster-global objects a test must create (login
  roles) are named off the clone db name so the testkit sweep reaps them.
- **Benches** (`benches/aql.rs`, `benches/validation.rs`, `benches/storage.rs`;
  criterion, `harness = false`): every bench
  emits a CPU flamegraph under `--profile-time`
  (`cargo bench -p ferroehr --bench aql -- --profile-time 10` →
  `target/criterion/<bench>/profile/flamegraph.svg`). New benches copy that
  file's `criterion::profiler::Profiler`-over-`pprof` impl — never enable
  pprof's own `criterion` feature (pinned to criterion ^0.5, incompatible
  with our 0.8). Profiling how-to: the `/flamegraph` skill.
  `benches/storage.rs` is the storage harness (#3367): it takes a testkit
  database, seeds a corpus sized by `STORAGE_BENCH_CLASS` (`poc`/`s`) behind one
  `seed()` seam, times commit/supersession, point reads, `version_at_time`,
  revision history, `If-Match`, AQL CONTAINS, archive/restore and one prune, and
  writes a JSON record with the database-side facts to
  `docs/benchmarks/storage/<generation>/`. It drives everything through
  `FerroEhrService` and the public storage API and discovers relations through
  `pg_stat_user_tables`, never a table name, so it measures a rewritten schema
  unchanged. A benchmark, never a conformance record.
- **One integration-test binary:** `tests/it/main.rs` + one `mod` per topic
  file. The OPT/archetype fixtures the suites upload live in the shared corpus
  at `corpus/fixtures/service`, reached as `../../corpus/fixtures/service`
  from `CARGO_MANIFEST_DIR`; a test in this crate never reaches into another
  crate's tree either. A new suite is a module registered in `main.rs`, never
  a new top-level `tests/*.rs`. The container suites (`multimedia_s3`,
  `adl2_vetdf_ferroterm`) are serialized by the nextest
  `containers` group, which matches them by module prefix — renaming one of
  those modules means updating `.config/nextest.toml`.
- Gates: `cargo clippy -p ferroehr --all-targets` +
  `cargo nextest run -p ferroehr` green before commit; the CNF pipeline
  (`bash scripts/conformance.sh`) must show zero drift vs the committed baseline
  at phase close. A red row is attributed spec-first
  (`.claude/rules/cnf-triage.md`): this server is a suspect, never assumed
  correct — never bend the catalogue/runner to match it.
