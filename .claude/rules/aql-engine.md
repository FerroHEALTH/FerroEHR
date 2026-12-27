---
paths: ["crates/openehr-query/**", "app/ferroehr/src/aql/**"]
---

# AQL engine rules

The AQL engine is the crown jewel — **built and extended**; this rule
governs maintenance and extension. It spans two locations:

- `crates/openehr-query/` — the spec crate: AQL 1.1.0 **lexer + AST + parser**
  (`logos` + `chumsky`, corpus-validated). Semantic path analysis consumes
  this AST inside the engine.
- `app/ferroehr/src/aql/` — the **execution engine**: AST → **our own typed
  query IR** → PostgreSQL, designed fresh over the node model,
  with path analysis driven by the **BMM-generated RM attribute model** (no
  reflection, no hand tables). The AQL terminology family
  (`TERMINOLOGY('expand')` merged into `matches` at semantic analysis; later
  stages typed rejects) is implemented. EHRbase's engine is prior art only.
- **Every unsupported construct is a typed, citable reject** — never a
  silent wrong answer, never a generic 500.

## No ANTLR, ever

The parser is `logos` + `chumsky` (`openehr-query`), reimplemented from the
QUERY 1.1.0 grammar — **no ANTLR runtime is ever a dependency of the server.**
This is done; don't revisit it.

## The pipeline (our design)

parse (`openehr-query`, done) → path analysis + typing against the
**BMM-generated RM attribute model** (+ WebTemplate where template context is
needed) → **AST → typed query IR** (our own Rust enums) → **IR → SQL** (via
`sea-query`: nested-set interval joins on the node table for CONTAINS,
`jsonb_path_query_first` for leaf extraction, `jsonb_path_query` as a
lateral set-returning function for array unnesting, `ext.openehr_magnitude`
and `ext.openehr_timestamp` for typed comparison/ordering; no jsonpath item
methods, no `JSON_TABLE`, no GIN
operator but the `@>` of `aql::sql::grams`) → execute (`sqlx`) →
assemble `RESULT_SET` (schema 1.1.0). Keep the IR a distinct pass — that is
what keeps the hard cases tractable — and do **not** collapse it away.

Every table and column the emitter names comes from the schema catalog
(`app/ferroehr/src/db/iden.rs`), whose tests pin each name against the clinical
migration set and refuse a column spelled as a string under `aql/sql/`; the one
exception is `derived_col`, for the output of a subquery or a set-returning
function, which no relation declares. Each `ext` helper the emitter calls ships
in the language and shape that measured fastest over the values it actually sees
— `sql` where the body reads its input once or twice and folds into the
statement, `plpgsql` for the three date/time parsers that read it many times
over — and two of them, `openehr_date_days` and `openehr_timestamp`, keep an
`EXCEPTION` block because the trapped cast measured cheaper than any guard that
would let the same cast run untrapped, while the other five open no
subtransaction at all. A value any helper refuses reads as NULL rather than
erroring.

Versioning semantics: `LATEST_VERSION` = the object's head row
(`vo_head.trunk_head_sys_version`), bound as a JOIN on the head's primary key
so the version row is reached through `pk_version` with `sys_version` bound,
never as an `EXISTS` the planner can answer through the commit-time index by
walking the object's trunk (#3453; `tests/it/storage_plans.rs` pins the probe
at eight buffers a loop); the restriction gate (`restricted_at IS NULL`) rides
the same join; `ALL_VERSIONS` = the append-only `version`
table unfiltered (supported); a version predicate on the commit instant is the
trunk row with the greatest `committed_at` at or before it. Every partitioned
relation the emitter names carries `tier = 'hot'` as a LITERAL, so the cold
partition is pruned at plan time and archived content leaves the queryable
store. A pure perf tuning of the SQL that isn't needed for correctness is a
`// TODO(perf):` for later optimization work.

## Spec sources (the oracle)

AQL semantics (grammar, operators, functions, `RESULT_SET`) are answered from
the vendored spec text at `docs/specs/openehr/QUERY/docs/AQL/` — never from
EHRbase behaviour. Conformance expectations derive from the CNF schedule
(`docs/specs/openehr/CNF/docs/platform_test_schedule/master05-func_tc_definition_query.adoc`
+ `master11-func_tc_querying.adoc`; the upstream Robot suites are reference
material only) and are **verified by the CNF QUERY chapter/AqlBasic capability**
(Veredictum) — the accept/reject envelope, status codes, and result
shapes. Use `/spec-lookup` and cite the section (spec-adherence.md).

## Boundary

`openehr-query` produces a parsed, semantically-analysable AST; everything after
(the IR, SQL generation via `sea-query`, execution via `sqlx`) lives in `ferroehr`.
Keep it clean: no SQL in the spec crate, no grammar/parsing in the server crate.
Behaviour is verified by the AQL corpus + the CNF pipeline — every engine
change ends with a `scripts/conformance.sh` run showing zero drift vs the
committed baseline.
