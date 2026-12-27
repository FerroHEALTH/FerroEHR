// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Criterion benches over the storage layer's hot paths against a real
//! `PostgreSQL` 18 database, with per-bench CPU flamegraphs and a JSON record
//! carrying the database-side facts beside the wall-clock.
//!
//! **A benchmark, never a conformance record** — conformance is the CNF suite
//! Veredictum runs — and no openEHR spec governs storage mechanics or
//! benchmarking: our own design/extension.
//!
//! ```text
//! STORAGE_BENCH_CLASS=poc cargo bench -p ferroehr --bench storage
//! cargo bench -p ferroehr --bench storage -- --profile-time 10
//! ```

#![expect(
    clippy::expect_used,
    reason = "bench fixture setup, database acquisition and profiler I/O: a \
              failed seed or an unwritable profile directory must abort the \
              bench loudly (there is no caller to return an error to)"
)]
#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the record this harness writes is a \
              JSON artifact, and the service read seams it times serve canonical \
              JSON bodies"
)]
#![expect(
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "the bench harness is a dev binary; the seed progress and the \
              profiler lifecycle go to the operator on stdio (no tracing \
              subscriber is installed)"
)]

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use criterion::measurement::WallTime;
use criterion::profiler::Profiler;
use criterion::{
    Bencher, BenchmarkGroup, Criterion, SamplingMode, criterion_group, criterion_main,
};
use futures::StreamExt as _;
use serde_json::{Value, json};
use sqlx::{PgPool, Row as _};
use tokio::runtime::Runtime;

use ferroehr::aql::ir::Params;
use ferroehr::aql::lineage::ArchetypeLineage;
use ferroehr::aql::sql::SqlCtx;
use ferroehr::config::profile::SpecProfile;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::service::version_update::{WriteRequest, change_type_coded};
use openehr_base::prelude::ObjectVersionId;
use openehr_its::rest::generated::common::{UpdateAudit, UpdateAuditData};
use openehr_rm::prelude::{Composition, PartyProxy};
use openehr_rm::v1_2::ehr_extract::common::extract::Extract;

/// The vendored CKM template the seed commits against: an encounter carrying
/// eight OBSERVATION archetypes, so a CONTAINS chain has a real ENTRY to find.
const SEED_TEMPLATE: &str = "vital-signs";

/// The second vendored CKM template every other seed commit uses: a GP data
/// set whose EVALUATIONs carry coded and text values, which the vital signs
/// carry none of, so the AQL hot paths filter on every value kind.
const SECOND_TEMPLATE: &str = "gp-data-set";

/// The identity every seeded version is composed and committed by.
const BENCH_PARTY: &str = "storage bench";

/// `audit_change_type` group codes (RM common master06 §Contributions).
const CREATION: &str = "249";
/// The `audit_change_type` modification code.
const MODIFICATION: &str = "251";

/// How many seed commits run at once: the work is I/O-bound on `PostgreSQL`,
/// so the width keeps the pool busy rather than the CPU.
const SEED_CONCURRENCY: usize = 16;

/// The retention window the prune bench asks for.
const PRUNE_RETENTION: Duration = Duration::from_hours(7 * 24);

/// How long a counter read waits for the pool's backends to publish.
///
/// NOTE: `PostgreSQL` docs §Cumulative Statistics System — a server process
/// "transmits new counts to shared memory just before going idle, but not more
/// frequently than once per `PGSTAT_MIN_INTERVAL`"; a shorter window leaves
/// the tail of one operation pending and attributes it to the next, which is
/// how a single probed commit reads back as having touched nothing at all.
const STATS_SETTLE: Duration = Duration::from_secs(11);

// ── the seed ────────────────────────────────────────────────────────────────

/// The corpus size one bench class seeds.
#[derive(Clone, Copy)]
struct BenchClass {
    /// The class token the record carries.
    name: &'static str,
    /// How many EHRs the corpus holds.
    ehrs: usize,
    /// How many compositions are spread over them.
    compositions: usize,
    /// How many persons the party store holds, each with one identifier.
    persons: usize,
}

impl BenchClass {
    /// The class `STORAGE_BENCH_CLASS` selects, `poc` by default.
    fn from_env() -> Self {
        // A bench knob, not server configuration: it sizes the corpus this
        // harness seeds and never reaches a running server.
        #[expect(
            clippy::disallowed_methods,
            reason = "`STORAGE_BENCH_CLASS` is a bench knob read by the harness itself; \
                      the config tree governs the server, which this never touches"
        )]
        let raw = std::env::var("STORAGE_BENCH_CLASS").unwrap_or_default();
        match raw.as_str() {
            "s" | "S" => Self {
                name: "s",
                ehrs: 100,
                compositions: 3_000,
                persons: 20_000,
            },
            _ => Self {
                name: "poc",
                ehrs: 20,
                compositions: 300,
                persons: 2_000,
            },
        }
    }
}

/// One seeded composition kept for the read benches.
struct Seeded {
    /// The EHR it lives in.
    ehr: EhrId,
    /// Its versioned-object id.
    vo: VoId,
    /// The `OBJECT_VERSION_ID` of its first version (superseded during the
    /// seed, so a point read by version uid reads a non-current version).
    first_version_uid: String,
}

/// Everything the benches read off one seeded corpus.
struct Corpus {
    /// The EHRs the corpus spans.
    ehrs: Vec<EhrId>,
    /// The example COMPOSITION of [`SEED_TEMPLATE`], which the write benches
    /// commit and every other seed commit writes.
    payload: Value,
    /// The example COMPOSITION of [`SECOND_TEMPLATE`], which the remaining
    /// seed commits write.
    second_payload: Value,
    /// The id of [`SECOND_TEMPLATE`].
    second_template_id: String,
    /// The template the payload is bound to.
    template_id: String,
    /// The ENTRY RM type the payload carries, which the CONTAINS chain targets.
    entry_rm_type: String,
    /// One kept composition per EHR, each with two versions.
    kept: Vec<Seeded>,
    /// How many persons the party store holds ([`person`]).
    persons: usize,
    /// An instant after the seed, for `version_at_time`.
    at: String,
    /// How long seeding took.
    seconds: f64,
    /// What the seed's composition commits cost in storage
    /// ([`storage_facts`]).
    storage: Value,
}

/// The vendored corpus file of one seed template.
fn corpus_file(template: &str, extension: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../corpus/templates/ckm/{template}.{extension}"))
}

/// Upload one vendored template and generate its committable example.
async fn seed_template(svc: &FerroEhrService, template: &str) -> (String, Value) {
    let xml = tokio::fs::read_to_string(corpus_file(template, "opt"))
        .await
        .expect("the vendored OPT is readable");
    let template_id = openehr_its::opt14::from_xml(&xml)
        .expect("the vendored OPT parses")
        .template_id
        .value;
    svc.template_adl14_upload(&xml)
        .await
        .expect("upload the seed template");
    // `medium` is the generator's fully-populated, committable level.
    let payload = svc
        .template_adl14_example(template_id.clone(), Some("medium".to_owned()), None)
        .await
        .expect("the template generates an example composition")
        .into_value();
    (template_id, payload)
}

/// A `PARTY_IDENTIFIED` proxy named [`BENCH_PARTY`].
fn committer() -> PartyProxy {
    openehr_its::json::from_canonical_value(&json!({
        "_type": "PARTY_IDENTIFIED", "name": BENCH_PARTY
    }))
    .expect("the bench committer decodes as a PARTY_PROXY")
}

/// The direct write of `data` by the bench committer, naming `preceding` as
/// the current version.
fn update_version(
    data: &Value,
    change_code: &str,
    preceding: Option<&str>,
) -> WriteRequest<Composition> {
    let mut request = WriteRequest::new(
        openehr_its::json::from_canonical_value(data)
            .expect("the seed payload decodes as a COMPOSITION"),
    );
    request.preceding = preceding.map(|raw| {
        raw.parse()
            .expect("the preceding uid is an OBJECT_VERSION_ID")
    });
    request.audit = Some(UpdateAudit::UpdateAudit(UpdateAuditData {
        _type: None,
        system_id: None,
        change_type: change_type_coded(change_code),
        description: None,
        committer: committer(),
        additional_properties: BTreeMap::new(),
    }));
    request
}

/// The first ENTRY RM type in a composition's content, `OBSERVATION` when the
/// payload carries none.
fn entry_rm_type(payload: &Value) -> String {
    payload
        .get("content")
        .and_then(Value::as_array)
        .and_then(|content| {
            content.iter().find_map(|item| {
                item.get("_type")
                    .and_then(Value::as_str)
                    .filter(|ty| {
                        matches!(
                            *ty,
                            "OBSERVATION" | "EVALUATION" | "INSTRUCTION" | "ACTION" | "ADMIN_ENTRY"
                        )
                    })
                    .map(str::to_owned)
            })
        })
        .unwrap_or_else(|| "OBSERVATION".to_owned())
}

/// Seed one corpus: the vendored template, `class.ehrs` EHRs, and
/// `class.compositions` commits of the template's own example composition
/// spread over them, one per EHR kept and superseded for the read benches.
async fn seed(svc: &Arc<FerroEhrService>, pool: &PgPool, class: BenchClass) -> Corpus {
    let start = Instant::now();
    let (template_id, payload) = seed_template(svc, SEED_TEMPLATE).await;
    let (second_template_id, second_payload) = seed_template(svc, SECOND_TEMPLATE).await;

    let ehrs: Vec<EhrId> = futures::stream::iter(0..class.ehrs)
        .map(|index| {
            let svc = Arc::clone(svc);
            async move {
                Box::pin(svc.create_ehr_meta(WriteRequest::new(Some(ehr_status(index)))))
                    .await
                    .map(|(id, _)| id)
                    .expect("create_ehr")
            }
        })
        .buffer_unordered(SEED_CONCURRENCY)
        .collect()
        .await;

    // Everything from here to the end of the seed is composition commits, so
    // the growth across it is what the stored compositions cost.
    let before = storage_sizes(pool).await;
    let commits: Vec<usize> = (0..class.compositions).collect();
    futures::stream::iter(commits)
        .map(|index| {
            let svc = Arc::clone(svc);
            // Alternating per pass over the EHRs, so every EHR holds both.
            let payload = if index.div_euclid(ehrs.len()).is_multiple_of(2) {
                payload.clone()
            } else {
                second_payload.clone()
            };
            let ehr = *ehrs.get(index % ehrs.len()).expect("the corpus holds EHRs");
            async move {
                svc.create_composition(ehr, update_version(&payload, CREATION, None))
                    .await
                    .expect("seed a composition");
            }
        })
        .buffer_unordered(SEED_CONCURRENCY)
        .collect::<Vec<()>>()
        .await;

    // One kept composition per EHR, superseded once so the version chain the
    // read benches walk has more than a single entry.
    let kept: Vec<Seeded> = futures::stream::iter(ehrs.clone())
        .map(|ehr| {
            let svc = Arc::clone(svc);
            let payload = payload.clone();
            async move {
                let first = svc
                    .create_composition(ehr, update_version(&payload, CREATION, None))
                    .await
                    .expect("seed the kept composition");
                let first_version_uid = first.version_uid();
                svc.update_composition(
                    ehr,
                    first.vo_id,
                    update_version(&payload, MODIFICATION, Some(&first_version_uid)),
                )
                .await
                .expect("supersede the kept composition");
                Seeded {
                    ehr,
                    vo: first.vo_id,
                    first_version_uid,
                }
            }
        })
        .buffer_unordered(SEED_CONCURRENCY)
        .collect()
        .await;

    seed_persons(svc, class.persons).await;

    let seconds = start.elapsed().as_secs_f64();
    let versions = class.compositions + 2 * kept.len();
    let storage = storage_facts(pool, &before, versions).await;
    println!(
        "seeded {} EHRs, {} compositions and {} persons in {seconds:.1}s",
        ehrs.len(),
        class.compositions + kept.len(),
        class.persons
    );
    // The clone starts with no planner statistics, and whether autovacuum's
    // first ANALYZE landed before or during a group decided that group's plans:
    // without them the node rows' foreign-key check walked every version of
    // the superseded object (#4340). Every round measures the statistics a
    // running server has (PostgreSQL docs § Updating Planner Statistics).
    sqlx::query("ANALYZE")
        .execute(pool)
        .await
        .expect("analyze the seeded database");
    // The partitioned parents' statistics, and `ehr`'s below the autoanalyze
    // threshold, as the server keeps them after a load (#4453).
    ferroehr::db::parent_statistics::refresh_pools(
        &ferroehr::db::domain::DomainPools::from_shared(pool),
    )
    .await
    .expect("analyze the seeded partitioned parents");
    Corpus {
        entry_rm_type: entry_rm_type(&payload),
        at: jiff::Timestamp::now().to_string(),
        ehrs,
        payload,
        second_payload,
        second_template_id,
        template_id,
        kept,
        persons: class.persons,
        seconds,
        storage,
    }
}

/// The subject uid of the `index`th seed EHR.
fn subject_uid(index: usize) -> String {
    format!("00000000-0000-4000-8000-{index:012}")
}

/// The `EHR_STATUS` of the `index`th seed EHR: its subject a `PARTY_REF` to a
/// PERSON by uid in the `local` namespace, the shape a lookup of an EHR by
/// its subject matches (#4442).
fn ehr_status(index: usize) -> openehr_rm::prelude::EhrStatus {
    openehr_its::json::from_canonical_value(&json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": {
            "_type": "PARTY_SELF",
            "external_ref": {
                "_type": "PARTY_REF",
                "namespace": "local",
                "type": "PERSON",
                "id": { "_type": "HIER_OBJECT_ID", "value": subject_uid(index) }
            }
        },
        "is_queryable": true,
        "is_modifiable": true
    }))
    .expect("the seed EHR_STATUS decodes")
}

/// The party store: one PERSON per identifier, each carrying a
/// `person_identifier` CLUSTER, for the lookup by an identifier value.
async fn seed_persons(svc: &Arc<FerroEhrService>, persons: usize) {
    futures::stream::iter(0..persons)
        .map(|index| {
            let svc = Arc::clone(svc);
            async move {
                svc.party_create(
                    PartyKind::Person,
                    WriteRequest::new(
                        openehr_its::json::from_canonical_value(&person(index))
                            .expect("the seed person decodes as a PERSON"),
                    ),
                )
                .await
                .expect("seed a person");
            }
        })
        .buffer_unordered(SEED_CONCURRENCY)
        .collect::<Vec<()>>()
        .await;
}

/// The `person_identifier` CLUSTER archetype of the seed persons.
const PERSON_IDENTIFIER_CLUSTER: &str = "openEHR-DEMOGRAPHIC-CLUSTER.person_identifier.v2";

/// The identifier of the `index`th seed person.
fn person_identifier(index: usize) -> String {
    format!("MRN-{index:07}")
}

/// A PERSON with one identity and one `person_identifier` CLUSTER whose ELEMENT
/// holds a `DV_IDENTIFIER` with its issuer, assigner and type.
fn person(index: usize) -> Value {
    json!({
        "_type": "PERSON",
        "archetype_node_id": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
        "archetype_details": { "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                "value": "openEHR-DEMOGRAPHIC-PERSON.person.v1" },
            "rm_version": "1.1.0" },
        "name": { "_type": "DV_TEXT", "value": format!("Person {index}") },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "archetype_node_id": "at0003",
            "name": { "_type": "DV_TEXT", "value": "legal name" },
            "details": {
                "_type": "ITEM_TREE",
                "archetype_node_id": "at0004",
                "name": { "_type": "DV_TEXT", "value": "structure" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0005",
                    "name": { "_type": "DV_TEXT", "value": "name" },
                    "value": { "_type": "DV_TEXT", "value": format!("Person {index}") }
                }]
            }
        }],
        "details": {
            "_type": "ITEM_TREE",
            "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "details" },
            "items": [{
                "_type": "CLUSTER",
                "archetype_node_id": PERSON_IDENTIFIER_CLUSTER,
                "archetype_details": { "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID", "value": PERSON_IDENTIFIER_CLUSTER },
                    "rm_version": "1.1.0" },
                "name": { "_type": "DV_TEXT", "value": "person identifier" },
                "items": [{
                    "_type": "ELEMENT",
                    "archetype_node_id": "at0001",
                    "name": { "_type": "DV_TEXT", "value": "identifier" },
                    "value": { "_type": "DV_IDENTIFIER", "issuer": "urn:issuer:hospital",
                        "assigner": "urn:issuer:hospital", "type": "MRN",
                        "id": person_identifier(index) }
                }]
            }]
        }
    })
}

/// The physical size of the stores a composition commit writes to, read at
/// one instant.
struct StorageSizes {
    /// `pg_total_relation_size` of every relation in the schema that holds
    /// `version`, keyed by `schema.relation`.
    clinical: BTreeMap<String, i64>,
    /// The heap of the `node` partitions alone (`pg_relation_size`).
    node_heap: i64,
    /// The `node` rows.
    node_rows: i64,
    /// `pg_total_relation_size` of the audit store, absent when this database
    /// carries none.
    audit_bytes: Option<i64>,
    /// The audit records, absent with the store.
    audit_records: Option<i64>,
}

/// Read [`StorageSizes`] now.
async fn storage_sizes(pool: &PgPool) -> StorageSizes {
    let rows = sqlx::query(
        "SELECT n.nspname || '.' || c.relname AS relation, pg_total_relation_size(c.oid) AS bytes \
           FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
          WHERE c.relkind IN ('r', 'm') \
            AND c.relnamespace = (SELECT relnamespace FROM pg_class WHERE oid = 'version'::regclass) \
          ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .expect("read the clinical relation sizes");
    let clinical = rows
        .iter()
        .map(|row| {
            (
                row.try_get::<String, _>("relation").expect("relation"),
                row.try_get::<i64, _>("bytes").expect("bytes"),
            )
        })
        .collect();
    let node: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COALESCE(sum(pg_relation_size(inhrelid)), 0)::bigint \
                   FROM pg_inherits WHERE inhparent = 'node'::regclass), \
                (SELECT count(*) FROM node)",
    )
    .fetch_one(pool)
    .await
    .expect("read the node heap and row count");
    let audit: Option<(i64, i64)> = sqlx::query_as(
        "SELECT (SELECT COALESCE(sum(pg_total_relation_size(c.oid)), 0)::bigint FROM pg_class c \
                  WHERE c.relkind IN ('r', 'm') AND c.relnamespace = 'audit'::regnamespace), \
                (SELECT count(*) FROM audit.audit_event)",
    )
    .fetch_one(pool)
    .await
    .ok();
    StorageSizes {
        clinical,
        node_heap: node.0,
        node_rows: node.1,
        audit_bytes: audit.map(|a| a.0),
        audit_records: audit.map(|a| a.1),
    }
}

/// What the seed's composition commits cost in storage (#4303): the growth
/// of the clinical relations, the `node` heap and the audit store between
/// `before` and now, over the `versions` composition versions committed in
/// between, beside the size of the canonical JSON they came from.
async fn storage_facts(pool: &PgPool, before: &StorageSizes, versions: usize) -> Value {
    let after = storage_sizes(pool).await;
    let per = |bytes: i64, count: i64| -> Value {
        match (u32::try_from(bytes), u32::try_from(count)) {
            (Ok(bytes), Ok(count)) if count > 0 => Value::from(f64::from(bytes) / f64::from(count)),
            _ => Value::Null,
        }
    };
    let versions = i64::try_from(versions).expect("the seed's version count fits an i64");
    let mut growth: Vec<(String, i64)> = after
        .clinical
        .iter()
        .map(|(relation, bytes)| {
            (
                relation.clone(),
                bytes - before.clinical.get(relation).copied().unwrap_or(0),
            )
        })
        .filter(|(_, delta)| *delta != 0)
        .collect();
    growth.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let clinical_bytes: i64 = growth.iter().map(|(_, delta)| delta).sum();
    let node_rows = after.node_rows - before.node_rows;
    let input: (Option<f64>, Option<f64>) = sqlx::query_as(
        "SELECT avg(octet_length(body))::float8, avg(pg_column_size(body))::float8 \
           FROM version WHERE kind = 'COMPOSITION' AND body IS NOT NULL",
    )
    .fetch_one(pool)
    .await
    .expect("read the stored body sizes");
    let node_row_bytes: Option<f64> =
        sqlx::query_scalar("SELECT avg(pg_column_size(n.*))::float8 FROM node n")
            .fetch_one(pool)
            .await
            .expect("read the node row width");
    let audit_records = after
        .audit_records
        .zip(before.audit_records)
        .map(|(a, b)| a - b);
    let audit_bytes = after
        .audit_bytes
        .zip(before.audit_bytes)
        .map(|(a, b)| a - b);
    json!({
        "composition_versions": versions,
        "bytes_per_composition_version": per(clinical_bytes, versions),
        "node_rows_per_version": per(node_rows, versions),
        "node_heap_bytes_per_row": per(after.node_heap - before.node_heap, node_rows),
        "node_row_bytes": node_row_bytes,
        "input_bytes_per_version": input.0,
        "stored_body_bytes_per_version": input.1,
        "audit_records": audit_records,
        "audit_bytes_per_record": match (audit_bytes, audit_records) {
            (Some(bytes), Some(records)) => per(bytes, records),
            _ => Value::Null,
        },
        "growth": growth
            .iter()
            .map(|(relation, bytes)| json!({ "relation": relation, "bytes": bytes }))
            .collect::<Vec<_>>(),
    })
}

// ── the database-side facts ─────────────────────────────────────────────────

/// The cumulative counters one relation carries at a snapshot.
#[derive(Clone)]
struct TableStats {
    /// Rows inserted since the database was created.
    ins: i64,
    /// Rows updated.
    upd: i64,
    /// Of those, updated HOT (no index entry written).
    hot_upd: i64,
    /// Rows deleted.
    del: i64,
    /// The planner's live-row estimate.
    live: i64,
    /// The planner's dead-row estimate.
    dead: i64,
    /// `pg_total_relation_size`: heap, indexes and TOAST together.
    bytes: i64,
}

/// One point-in-time read of the instruments the `PostgreSQL` docs name.
struct Snapshot {
    /// Per-relation counters, keyed by `schema.relation`.
    tables: BTreeMap<String, TableStats>,
    /// Buffer hits for this database.
    blks_hit: i64,
    /// Buffer reads that missed shared buffers.
    blks_read: i64,
    /// Committed transactions.
    xact_commit: i64,
    /// Parallel workers the executed plans asked for.
    parallel_workers_to_launch: i64,
    /// Parallel workers actually started.
    parallel_workers_launched: i64,
    /// The write-ahead-log insert position, when the role may read it.
    wal_lsn: Option<String>,
}

/// Read `pg_stat_user_tables`, `pg_stat_database` and the WAL position for
/// every relation in the pool's own `search_path`.
async fn snapshot(pool: &PgPool) -> Snapshot {
    tokio::time::sleep(STATS_SETTLE).await;
    // A session reuses the statistics snapshot it first read, so the cache is
    // dropped before every read (PostgreSQL docs §Cumulative Statistics System).
    drop(
        sqlx::query("SELECT pg_stat_clear_snapshot()")
            .execute(pool)
            .await,
    );
    let rows = sqlx::query(
        "SELECT schemaname, relname, n_tup_ins, n_tup_upd, n_tup_hot_upd, n_tup_del, \
                n_live_tup, n_dead_tup, pg_total_relation_size(relid) AS total_bytes \
           FROM pg_stat_user_tables \
          WHERE schemaname = ANY (current_schemas(false)) \
          ORDER BY schemaname, relname",
    )
    .fetch_all(pool)
    .await
    .expect("read pg_stat_user_tables");
    let mut tables = BTreeMap::new();
    for row in rows {
        let schema: String = row.try_get("schemaname").expect("schemaname");
        let relname: String = row.try_get("relname").expect("relname");
        tables.insert(
            format!("{schema}.{relname}"),
            TableStats {
                ins: row.try_get("n_tup_ins").unwrap_or_default(),
                upd: row.try_get("n_tup_upd").unwrap_or_default(),
                hot_upd: row.try_get("n_tup_hot_upd").unwrap_or_default(),
                del: row.try_get("n_tup_del").unwrap_or_default(),
                live: row.try_get("n_live_tup").unwrap_or_default(),
                dead: row.try_get("n_dead_tup").unwrap_or_default(),
                bytes: row.try_get("total_bytes").unwrap_or_default(),
            },
        );
    }
    let db = sqlx::query(
        "SELECT blks_hit, blks_read, xact_commit, parallel_workers_to_launch, \
                parallel_workers_launched \
           FROM pg_stat_database \
          WHERE datname = current_database()",
    )
    .fetch_one(pool)
    .await
    .expect("read pg_stat_database");
    Snapshot {
        tables,
        blks_hit: db.try_get("blks_hit").unwrap_or_default(),
        blks_read: db.try_get("blks_read").unwrap_or_default(),
        xact_commit: db.try_get("xact_commit").unwrap_or_default(),
        parallel_workers_to_launch: db.try_get("parallel_workers_to_launch").unwrap_or_default(),
        parallel_workers_launched: db.try_get("parallel_workers_launched").unwrap_or_default(),
        // NOTE: PostgreSQL docs §Backup Control Functions — reading the WAL
        // position may be refused for an unprivileged role, which the record
        // reports as an absent figure rather than a zero.
        wal_lsn: sqlx::query_scalar::<_, String>("SELECT pg_current_wal_lsn()::text")
            .fetch_one(pool)
            .await
            .ok(),
    }
}

/// The facts one operation produced: per-relation deltas plus the absolutes
/// that only make sense at the end of it.
async fn facts(pool: &PgPool, before: &Snapshot) -> Value {
    let after = snapshot(pool).await;
    let mut tables = Vec::new();
    for (name, stats) in &after.tables {
        let base = before.tables.get(name);
        let delta = |pick: fn(&TableStats) -> i64| pick(stats) - base.map_or(0, pick);
        // A relation nothing touched in this operation is noise in the record.
        if delta(|s| s.ins) == 0 && delta(|s| s.upd) == 0 && delta(|s| s.del) == 0 {
            continue;
        }
        tables.push(json!({
            "relation": name,
            "n_tup_ins_delta": delta(|s| s.ins),
            "n_tup_upd_delta": delta(|s| s.upd),
            "n_tup_hot_upd_delta": delta(|s| s.hot_upd),
            "n_tup_del_delta": delta(|s| s.del),
            "n_live_tup": stats.live,
            "n_dead_tup": stats.dead,
            "total_bytes": stats.bytes,
        }));
    }
    let wal_bytes = wal_delta(pool, before.wal_lsn.as_deref(), after.wal_lsn.as_deref()).await;
    json!({
        "tables": tables,
        "blks_hit_delta": after.blks_hit - before.blks_hit,
        "blks_read_delta": after.blks_read - before.blks_read,
        "xact_commit_delta": after.xact_commit - before.xact_commit,
        "parallel_workers_to_launch_delta":
            after.parallel_workers_to_launch - before.parallel_workers_to_launch,
        "parallel_workers_launched_delta":
            after.parallel_workers_launched - before.parallel_workers_launched,
        "wal_bytes": wal_bytes,
    })
}

/// Every relation the run put rows into, with its size, its live and dead
/// tuple estimates, and the exact dead-tuple percentage `pgstattuple` reads
/// off the heap at the end of the run.
async fn relations(pool: &PgPool) -> Value {
    let now = snapshot(pool).await;
    let exact = dead_tuple_percent(pool).await;
    let rows: Vec<Value> = now
        .tables
        .iter()
        .filter(|(_, stats)| stats.ins > 0)
        .map(|(name, stats)| {
            json!({
                "relation": name,
                "n_live_tup": stats.live,
                "n_dead_tup": stats.dead,
                "n_tup_upd": stats.upd,
                "n_tup_hot_upd": stats.hot_upd,
                "total_bytes": stats.bytes,
                "dead_tuple_percent": exact.get(name).cloned().unwrap_or(Value::Null),
            })
        })
        .collect();
    Value::Array(rows)
}

/// The exact dead-tuple percentage per plain relation from `pgstattuple`
/// (`PostgreSQL` docs, Additional Supplied Modules §pgstattuple), keyed by
/// `schema.relation`; empty when the extension cannot be created.
async fn dead_tuple_percent(pool: &PgPool) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    if sqlx::query("CREATE EXTENSION IF NOT EXISTS pgstattuple")
        .execute(pool)
        .await
        .is_err()
    {
        return out;
    }
    let rows = sqlx::query(
        "SELECT s.schemaname, s.relname, (pgstattuple(s.relid)).dead_tuple_percent AS pct \
           FROM pg_stat_user_tables s JOIN pg_class c ON c.oid = s.relid \
          WHERE s.schemaname = ANY (current_schemas(false)) AND c.relkind = 'r' AND s.n_tup_ins > 0",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    for row in rows {
        let schema: String = row.try_get("schemaname").unwrap_or_default();
        let relname: String = row.try_get("relname").unwrap_or_default();
        let pct: Option<f64> = row.try_get("pct").ok();
        out.insert(
            format!("{schema}.{relname}"),
            pct.map_or(Value::Null, Value::from),
        );
    }
    out
}

/// The WAL bytes written between two positions, absent when the role could not
/// read them.
async fn wal_delta(pool: &PgPool, before: Option<&str>, after: Option<&str>) -> Value {
    let (Some(before), Some(after)) = (before, after) else {
        return Value::Null;
    };
    sqlx::query_scalar::<_, i64>("SELECT pg_wal_lsn_diff($1::pg_lsn, $2::pg_lsn)::bigint")
        .bind(after)
        .bind(before)
        .fetch_one(pool)
        .await
        .ok()
        .map_or(Value::Null, Value::from)
}

/// What one representative commit costs the database: the WAL it writes and
/// the buffers it touches, around a single first-version commit.
async fn commit_probe(svc: &FerroEhrService, pool: &PgPool, corpus: &Corpus) -> Value {
    let ehr = *corpus.ehrs.first().expect("the corpus holds an EHR");
    let before = snapshot(pool).await;
    svc.create_composition(ehr, update_version(&corpus.payload, CREATION, None))
        .await
        .expect("the probed commit");
    json!({
        "operation": "create_composition",
        "commits": 1,
        "database": facts(pool, &before).await,
    })
}

/// `EXPLAIN (ANALYZE, BUFFERS, WAL, FORMAT JSON)` of the population CONTAINS
/// statement, inside a transaction that is rolled back
/// (`PostgreSQL` docs §EXPLAIN, "ANALYZE … use it inside a transaction and
/// roll back afterwards").
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn explain_population(pool: &PgPool, corpus: &Corpus) -> Value {
    let aql = population_aql(corpus);
    let ast = openehr_query::parser::parse_str(&aql).expect("the population AQL parses");
    let params = Params::default();
    let ir = ferroehr::aql::plan(&ast, &params, SpecProfile::default())
        .expect("the population AQL plans");
    let ctx = SqlCtx {
        system_id: "bench.ferroehr.org".to_owned(),
        ehr_ids: Vec::new(),
        ehr_scope_kind: ferroehr::aql::sql::EhrScopeKind::Named,
        ehr_access: ferroehr::access_eval::condition::AccessCondition::default(),
        limit: None,
        offset: None,
        archetype_lineage: Arc::new(ArchetypeLineage::default()),
        policy_parties: ferroehr::aql::sql::readers::PolicyParties::Served,
        access_settings: ferroehr::aql::sql::readers::EhrAccessReaders::Every,
        own_records: None,
        caseload: None,
        care_relationships: ferroehr::aql::sql::readers::CareRelationships::default(),
        composition_reads: ferroehr::aql::sql::composition_reads::CompositionReads::Every,
    };
    let prepared =
        ferroehr::aql::sql::build(&ir, &params, &ctx).expect("the population AQL lowers to SQL");
    let mut tx = pool.begin().await.expect("begin the explain transaction");
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!(
            "EXPLAIN (ANALYZE, BUFFERS, WAL, FORMAT JSON) {}",
            prepared.sql
        )),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the population statement");
    tx.rollback().await.expect("roll the explain back");
    summarise_plan(&aql, &plan)
}

/// The top plan node's shape, cost and indexes — a whole plan is hundreds of
/// lines and goes stale as noise.
fn summarise_plan(aql: &str, explain: &Value) -> Value {
    let plan = explain
        .get(0)
        .and_then(|first| first.get("Plan"))
        .unwrap_or(&Value::Null);
    let mut indexes = Vec::new();
    collect_indexes(plan, &mut indexes);
    indexes.sort();
    indexes.dedup();
    json!({
        "statement": aql,
        "node_type": plan.get("Node Type").cloned().unwrap_or(Value::Null),
        "actual_total_ms": plan.get("Actual Total Time").cloned().unwrap_or(Value::Null),
        "rows": plan.get("Actual Rows").cloned().unwrap_or(Value::Null),
        "shared_hit_blocks": plan.get("Shared Hit Blocks").cloned().unwrap_or(Value::Null),
        "shared_read_blocks": plan.get("Shared Read Blocks").cloned().unwrap_or(Value::Null),
        "wal_bytes": plan.get("WAL Bytes").cloned().unwrap_or(Value::Null),
        "wal_records": plan.get("WAL Records").cloned().unwrap_or(Value::Null),
        "index_names": indexes,
    })
}

/// Every `Index Name` anywhere in a plan tree.
fn collect_indexes(node: &Value, out: &mut Vec<String>) {
    if let Some(name) = node.get("Index Name").and_then(Value::as_str) {
        out.push(name.to_owned());
    }
    if let Some(children) = node.get("Plans").and_then(Value::as_array) {
        for child in children {
            collect_indexes(child, out);
        }
    }
}

// ── the benched operations ──────────────────────────────────────────────────

/// The CONTAINS chain the query benches run: EHR → COMPOSITION → the ENTRY the
/// seeded payload actually carries.
fn population_aql(corpus: &Corpus) -> String {
    format!(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c CONTAINS {} o LIMIT 50",
        corpus.entry_rm_type
    )
}

/// Configure one group for a database-bound operation: flat sampling (the
/// criterion book's recommendation for long-running benches) and a small
/// sample, so a class-`poc` run stays minutes rather than hours.
fn configure(group: &mut BenchmarkGroup<'_, WallTime>) {
    group.sampling_mode(SamplingMode::Flat);
    group.sample_size(10);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(5));
}

/// Run one benched operation and return its record entry: what criterion
/// measured, beside the database-side facts the measurement moved.
fn measured<B>(
    rt: &Runtime,
    pool: &PgPool,
    group: &mut BenchmarkGroup<'_, WallTime>,
    group_name: &str,
    name: &str,
    body: B,
) -> Value
where
    B: FnMut(&mut Bencher<'_, WallTime>),
{
    let before = rt.block_on(snapshot(pool));
    group.bench_function(name, body);
    let database = rt.block_on(facts(pool, &before));
    operation(group_name, name, &database)
}

/// The compositions of `exported` as an extract of new versioned objects,
/// each naming `template` in place of its own when one is given.
fn import_of(exported: &Value, template: Option<&str>) -> Extract {
    let mut extract = exported.clone();
    for chapter in extract
        .get_mut("chapters")
        .and_then(Value::as_array_mut)
        .expect("chapters")
    {
        let Some(items) = chapter.get_mut("items").and_then(Value::as_array_mut) else {
            continue;
        };
        items.retain(|item| {
            item.pointer("/item/_type").and_then(Value::as_str) == Some("X_VERSIONED_COMPOSITION")
        });
        for item in items {
            if let Some(template) = template {
                for version in item
                    .pointer_mut("/item/versions")
                    .and_then(Value::as_array_mut)
                    .expect("versions")
                {
                    *version
                        .pointer_mut("/data/archetype_details/template_id/value")
                        .expect("the template it names") = json!(template);
                }
            }
            let object = item
                .pointer("/item/uid/value")
                .and_then(Value::as_str)
                .expect("the versioned object's uid")
                .to_owned();
            let renewed = item
                .to_string()
                .replace(&object, &uuid::Uuid::now_v7().to_string());
            *item = serde_json::from_str(&renewed).expect("the item reads back");
        }
    }
    openehr_its::json::from_canonical_value(&extract).expect("an EXTRACT")
}

/// The import of one EHR's compositions into another: checked against their
/// template beside the import, and with a template this server lacks, which
/// leaves nothing to check. The distance between the two is what the check
/// costs an import (#8335).
fn bench_import(
    c: &mut Criterion,
    rt: &Runtime,
    svc: &FerroEhrService,
    pool: &PgPool,
    corpus: &Corpus,
) -> Vec<Value> {
    const GROUP: &str = "storage_import";
    let source = *corpus.ehrs.first().expect("the corpus holds an EHR");
    let target = *corpus.ehrs.last().expect("the corpus holds an EHR");
    let exported = rt
        .block_on(svc.export_ehr(source))
        .expect("export the source EHR");
    let mut group = c.benchmark_group(GROUP);
    configure(&mut group);
    let mut ops = Vec::new();
    for (name, template) in [
        ("import_checked", None),
        ("import_without_a_template", Some("Invented.Absent.v1")),
    ] {
        ops.push(measured(rt, pool, &mut group, GROUP, name, |b| {
            b.iter_custom(|iters| {
                let extracts: Vec<Extract> =
                    (0..iters).map(|_| import_of(&exported, template)).collect();
                rt.block_on(async {
                    let start = Instant::now();
                    for extract in extracts {
                        svc.import_ehr_extract(target, extract)
                            .await
                            .expect("import the compositions");
                    }
                    start.elapsed()
                })
            });
        }));
    }
    group.finish();
    ops
}

/// The write path: a first version, a blind supersession, and a supersession
/// that states the version it replaces (the `If-Match` shape).
fn bench_commit(
    c: &mut Criterion,
    rt: &Runtime,
    svc: &FerroEhrService,
    pool: &PgPool,
    corpus: &Corpus,
) -> Vec<Value> {
    const GROUP: &str = "storage_commit";
    let ehr = *corpus.ehrs.first().expect("the corpus holds an EHR");
    let mut group = c.benchmark_group(GROUP);
    configure(&mut group);
    let mut ops = Vec::new();

    ops.push(measured(
        rt,
        pool,
        &mut group,
        GROUP,
        "create_first_version",
        |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        svc.create_composition(
                            ehr,
                            update_version(&corpus.payload, CREATION, None),
                        )
                        .await
                        .expect("commit a first version");
                    }
                    start.elapsed()
                })
            });
        },
    ));

    // Each supersession needs the chain it extends, so the benched vo is
    // created once and its head carried across iterations.
    let mut head = rt.block_on(async {
        svc.create_composition(ehr, update_version(&corpus.payload, CREATION, None))
            .await
            .expect("the superseded chain's first version")
    });
    ops.push(measured(rt, pool, &mut group, GROUP, "supersede", |b| {
        b.iter_custom(|iters| {
            rt.block_on(async {
                let start = Instant::now();
                for _ in 0..iters {
                    head = svc
                        .update_composition(
                            ehr,
                            head.vo_id,
                            update_version(&corpus.payload, MODIFICATION, None),
                        )
                        .await
                        .expect("supersede");
                }
                start.elapsed()
            })
        });
    }));

    let mut checked = rt.block_on(async {
        svc.create_composition(ehr, update_version(&corpus.payload, CREATION, None))
            .await
            .expect("the If-Match chain's first version")
    });
    ops.push(measured(
        rt,
        pool,
        &mut group,
        GROUP,
        "supersede_if_match",
        |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        let preceding = checked.version_uid();
                        checked = svc
                            .update_composition(
                                ehr,
                                checked.vo_id,
                                update_version(&corpus.payload, MODIFICATION, Some(&preceding)),
                            )
                            .await
                            .expect("supersede under If-Match");
                    }
                    start.elapsed()
                })
            });
        },
    ));
    group.finish();
    ops
}

/// The read paths: by version uid, by versioned-object uid, at an instant, and
/// the revision history.
fn bench_read(
    c: &mut Criterion,
    rt: &Runtime,
    svc: &FerroEhrService,
    pool: &PgPool,
    corpus: &Corpus,
) -> Vec<Value> {
    const GROUP: &str = "storage_read";
    let kept = corpus.kept.first().expect("the corpus keeps a composition");
    let version_uid: ObjectVersionId = kept
        .first_version_uid
        .parse()
        .expect("the kept version uid is an OBJECT_VERSION_ID");
    let mut group = c.benchmark_group(GROUP);
    configure(&mut group);
    let ops = vec![
        measured(rt, pool, &mut group, GROUP, "by_version_uid", |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        svc.composition_at_version(kept.ehr, version_uid.clone())
                            .await
                            .expect("read by version uid")
                            .body
                            .into_value()
                            .expect("the stored COMPOSITION decodes");
                    }
                    start.elapsed()
                })
            });
        }),
        measured(
            rt,
            pool,
            &mut group,
            GROUP,
            "latest_by_versioned_object_uid",
            |b| {
                b.iter_custom(|iters| {
                    rt.block_on(async {
                        let start = Instant::now();
                        for _ in 0..iters {
                            svc.read_composition_raw(kept.ehr, kept.vo, None)
                                .await
                                .map(|r| {
                                    r.body.into_value().expect("the stored COMPOSITION decodes")
                                })
                                .expect("read the latest version");
                        }
                        start.elapsed()
                    })
                });
            },
        ),
        measured(rt, pool, &mut group, GROUP, "version_at_time", |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        svc.composition_version_at_time(kept.ehr, kept.vo, Some(corpus.at.clone()))
                            .await
                            .expect("read the version at an instant");
                    }
                    start.elapsed()
                })
            });
        }),
        measured(rt, pool, &mut group, GROUP, "revision_history", |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        svc.composition_revision_history(kept.ehr, kept.vo)
                            .await
                            .map(|r| r.body)
                            .expect("read the revision history");
                    }
                    start.elapsed()
                })
            });
        }),
    ];
    group.finish();
    ops
}

/// The CONTAINS chain, scoped to one EHR and over the whole population.
fn bench_query(
    c: &mut Criterion,
    rt: &Runtime,
    svc: &FerroEhrService,
    pool: &PgPool,
    corpus: &Corpus,
) -> Vec<Value> {
    const GROUP: &str = "storage_query";
    let aql = population_aql(corpus);
    let one_ehr = AqlQueryRequest {
        ehr_ids: vec![*corpus.ehrs.first().expect("an EHR")],
        ..AqlQueryRequest::default()
    };
    let mut group = c.benchmark_group(GROUP);
    configure(&mut group);
    let ops = vec![
        measured(rt, pool, &mut group, GROUP, "contains_one_ehr", |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        svc.execute_aql(&aql, None, &one_ehr)
                            .await
                            .expect("the single-EHR CONTAINS query executes");
                    }
                    start.elapsed()
                })
            });
        }),
        measured(rt, pool, &mut group, GROUP, "contains_population", |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        svc.execute_aql(&aql, None, &AqlQueryRequest::default())
                            .await
                            .expect("the population CONTAINS query executes");
                    }
                    start.elapsed()
                })
            });
        }),
    ];
    group.finish();
    ops
}

/// The `blood_pressure.v2` EVENT the path benches descend through: the
/// repeated `events[at0006]` under the `at0001` HISTORY, then its `at0003`
/// `ITEM_TREE`.
const BP_EVENT: &str = "o/data[at0001]/events[at0006]/data[at0003]";

/// The `ELEMENT`s read under [`BP_EVENT`], sibling leaves of one `ITEM_TREE`:
/// systolic, diastolic and mean arterial pressure.
const BP_LEAVES: [&str; 3] = ["at0004", "at0005", "at1006"];

/// An AQL statement selecting the first `leaves` sibling leaves of
/// [`BP_EVENT`] from every blood-pressure OBSERVATION, with `ORDER BY`
/// (which keeps the flat FROM shape) or without (which takes the
/// LIMIT-streaming shape, QUERY master03 §LIMIT).
fn sibling_leaves_aql(leaves: usize, ordered: bool) -> String {
    let columns: Vec<String> = BP_LEAVES
        .iter()
        .take(leaves)
        .map(|node| format!("{BP_EVENT}/items[{node}]/value/magnitude"))
        .collect();
    format!(
        "SELECT {} FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]{} LIMIT 50",
        columns.join(", "),
        if ordered { " ORDER BY c/uid/value" } else { "" }
    )
}

/// The FROM shape `aql` lowers to for a population query, read off the SQL
/// the generator emits: `streaming` binds each structure step with
/// `LEFT JOIN LATERAL`, `flat` with a comma-listed `LATERAL` subquery probe
/// (#3733, #4431).
fn from_shape(aql: &str) -> &'static str {
    let ast = openehr_query::parser::parse_str(aql).expect("the path AQL parses");
    let params = Params::default();
    let ir =
        ferroehr::aql::plan(&ast, &params, SpecProfile::default()).expect("the path AQL plans");
    let ctx = SqlCtx {
        system_id: "bench.ferroehr.org".to_owned(),
        ehr_ids: Vec::new(),
        ehr_scope_kind: ferroehr::aql::sql::EhrScopeKind::Named,
        ehr_access: ferroehr::access_eval::condition::AccessCondition::default(),
        limit: Some(50),
        offset: None,
        archetype_lineage: Arc::new(ArchetypeLineage::default()),
        policy_parties: ferroehr::aql::sql::readers::PolicyParties::Served,
        access_settings: ferroehr::aql::sql::readers::EhrAccessReaders::Every,
        own_records: None,
        caseload: None,
        care_relationships: ferroehr::aql::sql::readers::CareRelationships::default(),
        composition_reads: ferroehr::aql::sql::composition_reads::CompositionReads::Every,
    };
    let sql = ferroehr::aql::sql::build(&ir, &params, &ctx)
        .expect("the path AQL lowers to SQL")
        .sql;
    if sql.contains("LEFT JOIN LATERAL") {
        "streaming"
    } else {
        "flat"
    }
}

/// The per-row path bindings (#3747): two and three sibling leaves under the
/// repeated EVENT of every blood-pressure OBSERVATION in the corpus, in the
/// flat FROM shape and in the streaming one.
fn bench_paths(
    c: &mut Criterion,
    rt: &Runtime,
    svc: &FerroEhrService,
    pool: &PgPool,
) -> Vec<Value> {
    const GROUP: &str = "storage_paths";
    let mut group = c.benchmark_group(GROUP);
    configure(&mut group);
    let mut ops = Vec::new();
    for (ordered, expected) in [(true, "flat"), (false, "streaming")] {
        for leaves in [2, 3] {
            let aql = sibling_leaves_aql(leaves, ordered);
            let shape = from_shape(&aql);
            assert_eq!(
                shape, expected,
                "the `{expected}` path bench lowered to the {shape} shape: {aql}"
            );
            let name = format!("{expected}_{leaves}_sibling_leaves");
            let mut op = measured(rt, pool, &mut group, GROUP, &name, |b| {
                b.iter_custom(|iters| {
                    rt.block_on(async {
                        let start = Instant::now();
                        for _ in 0..iters {
                            svc.execute_aql(&aql, None, &AqlQueryRequest::default())
                                .await
                                .expect("the sibling-leaves query executes");
                        }
                        start.elapsed()
                    })
                });
            });
            if let Some(fields) = op.as_object_mut() {
                fields.insert("statement".to_owned(), Value::from(aql));
                fields.insert("from_shape".to_owned(), Value::from(shape));
            }
            ops.push(op);
        }
    }
    group.finish();
    ops
}

/// One data value of a seed payload, addressed as an AQL path under the ENTRY
/// that holds it.
struct PayloadLeaf {
    /// The RM type of that ENTRY.
    entry_type: String,
    /// The archetype id of the ENTRY the path starts from.
    observation: String,
    /// The path from that OBSERVATION to the `DV_*` object, `o/…`.
    path: String,
    /// The `DV_*` type of the value.
    dv_type: String,
    /// The scalar attribute AQL compares on, relative to the value
    /// (`magnitude`, `value`, `defining_code/code_string`).
    scalar: &'static str,
    /// The scalar as the payload carries it.
    literal: Value,
    /// The holding ELEMENT's node id and name, when an ELEMENT holds it.
    element: Option<(String, String)>,
}

impl PayloadLeaf {
    /// The path to the scalar AQL compares on.
    fn scalar_path(&self) -> String {
        format!("{}/{}", self.path, self.scalar)
    }

    /// The scalar as an AQL literal: a number bare, a string quoted, `None`
    /// for a string a plain single-quoted literal cannot carry.
    fn aql_literal(&self) -> Option<String> {
        match &self.literal {
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) if !s.contains(['\'', '\\']) => Some(format!("'{s}'")),
            _ => None,
        }
    }
}

/// The attribute AQL compares a `DV_*` value on, for the types the hot paths
/// filter and project.
fn comparable_scalar(dv_type: &str) -> Option<&'static str> {
    match dv_type {
        "DV_QUANTITY" | "DV_COUNT" => Some("magnitude"),
        "DV_CODED_TEXT" => Some("defining_code/code_string"),
        "DV_TEXT" | "DV_DATE_TIME" | "DV_DATE" | "DV_TIME" | "DV_BOOLEAN" | "DV_DURATION" => {
            Some("value")
        }
        "DV_PROPORTION" => Some("numerator"),
        "DV_IDENTIFIER" => Some("id"),
        _ => None,
    }
}

/// Collects every `DV_*` value below `node`, `path` being the AQL path that
/// reaches `node`; a LOCATABLE child steps as `attribute[node_id]`.
fn collect_leaves(
    entry_type: &str,
    observation: &str,
    node: &Value,
    path: &str,
    element: Option<&(String, String)>,
    out: &mut Vec<PayloadLeaf>,
) {
    let Some(fields) = node.as_object() else {
        return;
    };
    for (attribute, child) in fields {
        // The node's own identity and the participation and audit trees are
        // not values a clinical query reads.
        if matches!(
            attribute.as_str(),
            "_type"
                | "name"
                | "archetype_node_id"
                | "archetype_details"
                | "uid"
                | "links"
                | "feeder_audit"
                | "subject"
                | "provider"
                | "other_participations"
        ) {
            continue;
        }
        let children: Vec<&Value> = match child {
            Value::Array(items) => items.iter().collect(),
            other => vec![other],
        };
        for item in children {
            let Some(ty) = item.get("_type").and_then(Value::as_str) else {
                continue;
            };
            if ty.starts_with("DV_") {
                let Some(scalar) = comparable_scalar(ty) else {
                    continue;
                };
                let mut literal = item;
                for step in scalar.split('/') {
                    literal = literal.get(step).unwrap_or(&Value::Null);
                }
                if literal.is_null() {
                    continue;
                }
                out.push(PayloadLeaf {
                    entry_type: entry_type.to_owned(),
                    observation: observation.to_owned(),
                    path: format!("{path}/{attribute}"),
                    dv_type: ty.to_owned(),
                    scalar,
                    literal: literal.clone(),
                    element: element.cloned(),
                });
                continue;
            }
            let Some(node_id) = item.get("archetype_node_id").and_then(Value::as_str) else {
                continue;
            };
            let holder = (ty == "ELEMENT").then(|| {
                let name = item
                    .pointer("/name/value")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                (node_id.to_owned(), name.to_owned())
            });
            collect_leaves(
                entry_type,
                observation,
                item,
                &format!("{path}/{attribute}[{node_id}]"),
                holder.as_ref(),
                out,
            );
        }
    }
}

/// Every `DV_*` value the seed payloads' ENTRYs carry, in document order, one
/// entry per distinct path; an ENTRY nested in a SECTION is reached too.
fn payload_leaves(payloads: &[&Value]) -> Vec<PayloadLeaf> {
    /// Walks `node` for ENTRYs, descending through everything else.
    fn entries(node: &Value, out: &mut Vec<PayloadLeaf>) {
        match node {
            Value::Array(items) => items.iter().for_each(|item| entries(item, out)),
            Value::Object(fields) => {
                let ty = fields
                    .get("_type")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let archetype = fields.get("archetype_node_id").and_then(Value::as_str);
                if let (true, Some(archetype)) = (
                    matches!(
                        ty,
                        "OBSERVATION" | "EVALUATION" | "INSTRUCTION" | "ACTION" | "ADMIN_ENTRY"
                    ),
                    archetype,
                ) {
                    collect_leaves(ty, archetype, node, "o", None, out);
                    return;
                }
                fields.values().for_each(|child| entries(child, out));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for payload in payloads {
        if let Some(content) = payload.get("content") {
            entries(content, &mut out);
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|leaf| seen.insert((leaf.observation.clone(), leaf.path.clone())));
    out
}

/// The first leaf of one of `types` whose scalar an AQL literal can carry.
fn first_leaf<'a>(leaves: &'a [PayloadLeaf], types: &[&str]) -> Option<&'a PayloadLeaf> {
    leaves
        .iter()
        .find(|leaf| types.contains(&leaf.dv_type.as_str()) && leaf.aql_literal().is_some())
}

/// The widest projection the seed payload offers: every comparable scalar of
/// the OBSERVATION that carries the most, at most [`WIDE_COLUMNS`] of them.
fn wide_projection(leaves: &[PayloadLeaf]) -> (String, String, Vec<String>) {
    let mut per_entry: BTreeMap<(&str, &str), Vec<&PayloadLeaf>> = BTreeMap::new();
    for leaf in leaves {
        per_entry
            .entry((leaf.entry_type.as_str(), leaf.observation.as_str()))
            .or_default()
            .push(leaf);
    }
    let ((entry_type, archetype), widest) = per_entry
        .into_iter()
        .max_by_key(|(_, leaves)| leaves.len())
        .expect("the seed payloads carry an ENTRY with values");
    let columns = widest
        .iter()
        .take(WIDE_COLUMNS)
        .map(|leaf| leaf.scalar_path())
        .collect();
    (entry_type.to_owned(), archetype.to_owned(), columns)
}

/// The most columns the wide projection selects.
const WIDE_COLUMNS: usize = 16;

/// The archetype every AQL hot path but the wide projection descends into.
const BP_ARCHETYPE: &str = "openEHR-EHR-OBSERVATION.blood_pressure.v2";

/// One AQL hot path: its record name, the statement and its scope.
struct AqlHotPath {
    /// The operation name in the record.
    name: &'static str,
    /// The AQL text.
    aql: String,
    /// Whether it runs over one EHR (`true`) or the whole population.
    one_ehr: bool,
    /// The query parameters it binds.
    parameters: BTreeMap<String, Value>,
}

impl AqlHotPath {
    /// A hot path over the whole population with no parameter.
    fn population(name: &'static str, aql: String) -> Self {
        Self {
            name,
            aql,
            one_ehr: false,
            parameters: BTreeMap::new(),
        }
    }
}

/// The AQL hot paths the storage layout decides the cost of, built from the
/// seed payload so every statement matches what was committed: CONTAINS as an
/// existence test, a node predicate on archetype and name, a WHERE on a
/// quantity, a coded value, a date-time and a text value, the widest
/// projection, whole-object projections, a lookup of a person by an
/// identifier value over the party store, a lookup of an EHR by its subject,
/// and a version at a point in time.
fn aql_hot_paths(corpus: &Corpus) -> Vec<AqlHotPath> {
    let leaves = payload_leaves(&[&corpus.payload, &corpus.second_payload]);
    let bp_from =
        format!("FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{BP_ARCHETYPE}]");
    let filter = |name: &'static str, types: &[&str], op: &str, order: bool| {
        let Some(leaf) = first_leaf(&leaves, types) else {
            println!(
                "storage_aql: the seed payload carries no {types:?} value; `{name}` is not run"
            );
            return None;
        };
        let scalar = leaf.scalar_path();
        let literal = leaf.aql_literal().unwrap_or_default();
        Some(AqlHotPath {
            name,
            aql: format!(
                "SELECT c/uid/value, {scalar} FROM EHR e CONTAINS COMPOSITION c \
                 CONTAINS {} o[{}] WHERE {scalar} {op} {literal}{} LIMIT 50",
                leaf.entry_type,
                leaf.observation,
                if order {
                    format!(" ORDER BY {scalar} DESC")
                } else {
                    String::new()
                }
            ),
            one_ehr: false,
            parameters: BTreeMap::new(),
        })
    };
    let named = leaves
        .iter()
        .filter(|leaf| leaf.observation == BP_ARCHETYPE)
        .find_map(|leaf| {
            leaf.element
                .as_ref()
                .filter(|(_, name)| !name.is_empty() && !name.contains(['\'', '\\']))
        })
        .expect("the blood-pressure OBSERVATION holds a named ELEMENT");
    let (wide_entry, wide_archetype, wide_columns) = wide_projection(&leaves);
    let wide = |name: &'static str, one_ehr: bool| AqlHotPath {
        name,
        aql: format!(
            "SELECT c/uid/value, {} FROM EHR e CONTAINS COMPOSITION c \
             CONTAINS {wide_entry} o[{wide_archetype}]{}",
            wide_columns.join(", "),
            if one_ehr { "" } else { " LIMIT 50" }
        ),
        one_ehr,
        parameters: BTreeMap::new(),
    };
    let filters = [
        filter("where_magnitude", &["DV_QUANTITY", "DV_COUNT"], ">=", true),
        filter("where_coded", &["DV_CODED_TEXT"], "=", false),
        filter("where_date_time", &["DV_DATE_TIME"], "<=", false),
        filter("where_text", &["DV_TEXT"], "=", false),
    ];
    let mut paths = vec![
        AqlHotPath::population("contains_exists", format!("SELECT count(c) {bp_from}")),
        AqlHotPath::population(
            "node_predicate",
            format!(
                "SELECT c/uid/value {bp_from} CONTAINS ELEMENT x[{}, '{}'] LIMIT 50",
                named.0, named.1
            ),
        ),
    ];
    paths.extend(filters.into_iter().flatten());
    paths.extend([
        wide("wide_projection_one_ehr", true),
        wide("wide_projection_population", false),
        AqlHotPath::population("select_observation", format!("SELECT o {bp_from} LIMIT 50")),
        AqlHotPath {
            name: "select_composition_one_ehr",
            aql: "SELECT c FROM EHR e CONTAINS COMPOSITION c".to_owned(),
            one_ehr: true,
            parameters: BTreeMap::new(),
        },
        person_identifier_lookup(corpus),
        ehr_by_subject(corpus),
        AqlHotPath::population(
            "aql_version_at_time",
            format!(
                "SELECT c/uid/value FROM EHR e CONTAINS VERSION \
                 v[commit_audit/time_committed <= '{}'] CONTAINS COMPOSITION c LIMIT 50",
                corpus.at
            ),
        ),
    ]);
    paths
}

/// A partner's lookup of one person by an identifier value over the party
/// store, the one hot path with a parameter (#4437).
fn person_identifier_lookup(corpus: &Corpus) -> AqlHotPath {
    // The middle person, so the lookup walks nothing the seed order favours.
    let middle = corpus.persons.div_euclid(2);
    AqlHotPath {
        name: "person_identifier_lookup",
        aql: "SELECT p/uid/value, id/items[at0001]/value/type, \
              id/items[at0001]/value/issuer, id/items[at0001]/value/assigner \
              FROM PERSON p CONTAINS CLUSTER id[openEHR-DEMOGRAPHIC-CLUSTER.person_identifier.v2] \
              WHERE id/items[at0001]/value/id = $v"
            .to_owned(),
        one_ehr: false,
        parameters: BTreeMap::from([("v".to_owned(), Value::from(person_identifier(middle)))]),
    }
}

/// A lookup of one EHR by the subject of its `EHR_STATUS`, the middle seed EHR
/// (#4442).
fn ehr_by_subject(corpus: &Corpus) -> AqlHotPath {
    AqlHotPath {
        name: "ehr_by_subject",
        aql: "SELECT e/ehr_id/value FROM EHR e \
              WHERE e/ehr_status/subject/external_ref/id/value = $u \
              AND e/ehr_status/subject/external_ref/namespace = $n"
            .to_owned(),
        one_ehr: false,
        parameters: BTreeMap::from([
            (
                "u".to_owned(),
                Value::from(subject_uid(corpus.ehrs.len().div_euclid(2))),
            ),
            ("n".to_owned(), Value::from("local")),
        ]),
    }
}

/// The rows one AQL execution returned.
fn result_rows(result_set: &Value) -> usize {
    result_set
        .get("rows")
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

/// The AQL hot paths ([`aql_hot_paths`]), each checked to return rows before
/// it is timed, so a statement that matches nothing cannot pass as fast.
fn bench_aql(
    c: &mut Criterion,
    rt: &Runtime,
    svc: &FerroEhrService,
    pool: &PgPool,
    corpus: &Corpus,
) -> Vec<Value> {
    const GROUP: &str = "storage_aql";
    // The second EHR: the write benches commit into the first, so its size
    // depends on how many iterations they ran.
    let one_ehr = AqlQueryRequest {
        ehr_ids: vec![*corpus.ehrs.get(1).expect("a second EHR")],
        ..AqlQueryRequest::default()
    };
    let mut group = c.benchmark_group(GROUP);
    configure(&mut group);
    let mut ops = Vec::new();
    for path in aql_hot_paths(corpus) {
        let request = if path.one_ehr {
            one_ehr.clone()
        } else {
            AqlQueryRequest {
                parameters: path.parameters.clone(),
                ..AqlQueryRequest::default()
            }
        };
        println!("storage_aql: `{}` runs {}", path.name, path.aql);
        let rows = rt.block_on(async {
            let outcome = svc
                .execute_aql(&path.aql, None, &request)
                .await
                .expect("the hot path executes before it is timed");
            result_rows(
                &outcome
                    .result_set
                    .to_value()
                    .expect("the RESULT_SET writes"),
            )
        });
        assert!(
            rows > 0,
            "the `{}` hot path returned no rows: {}",
            path.name,
            path.aql
        );
        let mut op = measured(rt, pool, &mut group, GROUP, path.name, |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        svc.execute_aql(&path.aql, None, &request)
                            .await
                            .expect("the hot path executes");
                    }
                    start.elapsed()
                })
            });
        });
        if let Some(fields) = op.as_object_mut() {
            fields.insert("statement".to_owned(), Value::from(path.aql));
            fields.insert("rows".to_owned(), Value::from(rows));
            fields.insert("one_ehr".to_owned(), Value::from(path.one_ehr));
        }
        ops.push(op);
    }
    group.finish();
    ops
}

/// The lifecycle paths: archive and restore of one EHR, and one retention
/// prune of the event outbox.
fn bench_lifecycle(
    c: &mut Criterion,
    rt: &Runtime,
    svc: &FerroEhrService,
    pool: &PgPool,
    corpus: &Corpus,
) -> Vec<Value> {
    const GROUP: &str = "storage_lifecycle";
    let subject = *corpus.ehrs.last().expect("the corpus holds an EHR");
    let mut group = c.benchmark_group(GROUP);
    configure(&mut group);
    let ops = vec![
        // Archive and restore are each other's setup, so only the measured half of
        // the pair is timed; `iter_custom` is what makes that expressible.
        measured(rt, pool, &mut group, GROUP, "archive_ehr", |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let mut total = Duration::ZERO;
                    for _ in 0..iters {
                        let start = Instant::now();
                        svc.archive_ehrs(&[subject]).await.expect("archive the EHR");
                        total += start.elapsed();
                        svc.restore_archived_ehrs(&[subject])
                            .await
                            .expect("restore the EHR");
                    }
                    total
                })
            });
        }),
        measured(rt, pool, &mut group, GROUP, "restore_ehr", |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let mut total = Duration::ZERO;
                    for _ in 0..iters {
                        svc.archive_ehrs(&[subject]).await.expect("archive the EHR");
                        let start = Instant::now();
                        svc.restore_archived_ehrs(&[subject])
                            .await
                            .expect("restore the EHR");
                        total += start.elapsed();
                    }
                    total
                })
            });
        }),
        // NOTE: the seeded rows are younger than the window, so the prune deletes
        // nothing, which keeps it repeatable: the measurement is the retention
        // statement's scan over the seeded outbox.
        measured(rt, pool, &mut group, GROUP, "retention_prune", |b| {
            b.iter_custom(|iters| {
                rt.block_on(async {
                    let start = Instant::now();
                    for _ in 0..iters {
                        ferroehr::extensions::outbox::prune(pool, PRUNE_RETENTION)
                            .await
                            .expect("prune the outbox");
                    }
                    start.elapsed()
                })
            });
        }),
    ];
    group.finish();
    ops
}

// ── the record ──────────────────────────────────────────────────────────────

/// Criterion's output root, `CRITERION_HOME` when set.
fn criterion_home() -> PathBuf {
    #[expect(
        clippy::disallowed_methods,
        reason = "`CRITERION_HOME` is criterion's own documented output-directory variable, \
                  read here to find the estimates criterion just wrote"
    )]
    let home = std::env::var("CRITERION_HOME").ok();
    home.map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/criterion"),
        PathBuf::from,
    )
}

/// What criterion recorded for one benchmark id.
struct Measured {
    /// How many times the routine ran across every sample.
    iterations: f64,
    /// The mean point estimate, in nanoseconds per iteration.
    mean_ns: Value,
    /// The median point estimate, in nanoseconds per iteration.
    median_ns: Value,
    /// Nanoseconds per iteration for each sample, ascending.
    per_iteration: Vec<f64>,
}

/// The timings criterion recorded for one benchmark id, empty when it ran in
/// profile mode (`--profile-time` measures nothing).
fn timings(group: &str, name: &str) -> Measured {
    let dir = criterion_home().join(group).join(name).join("new");
    let estimates: Option<Value> = std::fs::read_to_string(dir.join("estimates.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok());
    let sample: Option<Value> = std::fs::read_to_string(dir.join("sample.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok());
    let point = |key: &str| {
        estimates
            .as_ref()
            .and_then(|e| e.get(key))
            .and_then(|e| e.get("point_estimate"))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let mut per_iteration = Vec::new();
    let mut iterations = 0.0_f64;
    if let Some(sample) = &sample {
        let times = sample.get("times").and_then(Value::as_array);
        let iters = sample.get("iters").and_then(Value::as_array);
        if let (Some(times), Some(iters)) = (times, iters) {
            for (time, count) in times.iter().zip(iters.iter()) {
                if let (Some(time), Some(count)) = (time.as_f64(), count.as_f64())
                    && count > 0.0
                {
                    iterations += count;
                    per_iteration.push(time / count);
                }
            }
        }
    }
    per_iteration.sort_by(f64::total_cmp);
    Measured {
        iterations,
        mean_ns: point("mean"),
        median_ns: point("median"),
        per_iteration,
    }
}

/// One record entry: the benchmark's timings beside the database-side facts
/// its measurement moved.
fn operation(group: &str, name: &str, database: &Value) -> Value {
    let measured = timings(group, name);
    // Nearest-rank percentiles over criterion's own samples: integer ranks, so
    // a published figure does not depend on a rounding mode.
    let at = |pct: usize| -> Value {
        if measured.per_iteration.is_empty() {
            return Value::Null;
        }
        let rank = (pct * measured.per_iteration.len()).div_ceil(100).max(1);
        measured
            .per_iteration
            .get(rank - 1)
            .copied()
            .map_or(Value::Null, Value::from)
    };
    json!({
        "name": name,
        "iterations": measured.iterations,
        "samples": measured.per_iteration.len(),
        "mean_ns": measured.mean_ns,
        "median_ns": measured.median_ns,
        "p50_ns": at(50),
        "p95_ns": at(95),
        "p99_ns": at(99),
        "database": database,
    })
}

/// Whether one record entry carries timings at all.
fn has_timings(operation: &Value) -> bool {
    operation
        .get("samples")
        .and_then(Value::as_u64)
        .is_some_and(|samples| samples > 0)
}

/// The schema generation the record is filed under.
async fn generation(pool: &PgPool) -> String {
    if let Ok(name) = sqlx::query_scalar::<_, String>("SELECT ext.storage_generation()")
        .fetch_one(pool)
        .await
    {
        return name;
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "`STORAGE_BENCH_GENERATION` labels the record this harness writes; \
                  it is a bench knob and never reaches a running server"
    )]
    let override_name = std::env::var("STORAGE_BENCH_GENERATION").ok();
    override_name
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "generation-1".to_owned())
}

/// The machine's total memory as the operating system reports it.
fn memory_bytes() -> Value {
    let probe = if cfg!(target_os = "macos") {
        std::process::Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()
            .and_then(|out| String::from_utf8(out.stdout).ok())
    } else {
        std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|raw| {
                raw.lines()
                    .find_map(|line| line.strip_prefix("MemTotal:"))
                    .and_then(|rest| rest.split_whitespace().next())
                    // /proc/meminfo reports kibibytes.
                    .and_then(|kib| kib.parse::<i64>().ok())
                    .map(|kib| (kib * 1024).to_string())
            })
    };
    probe
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .map_or(Value::Null, Value::from)
}

/// The commit the measurement was taken at, so the record is re-checkable.
fn git_head() -> String {
    std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map_or_else(|| "unknown".to_owned(), |rev| rev.trim().to_owned())
}

/// Write the record under `docs/benchmarks/storage/<generation>/<class>/`, so
/// each class the lane offers keeps a baseline of its own.
fn write_record(generation: &str, class: &str, record: &Value) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/benchmarks/storage")
        .join(generation)
        .join(class);
    std::fs::create_dir_all(&dir).expect("the record directory must be creatable");
    let path = dir.join("record.json");
    std::fs::write(
        &path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(record).expect("render the record")
        ),
    )
    .expect("the record must be writable");
    println!("storage benchmark record: {}", path.display());
}

// ── the harness ─────────────────────────────────────────────────────────────

/// Seed one corpus, run every group against it, and write the record.
fn storage(c: &mut Criterion) {
    let class = BenchClass::from_env();
    let rt = Runtime::new().expect("the bench tokio runtime must start");
    let db = rt
        .block_on(testkit::db())
        .expect("the testkit database must be available");
    let pool = db.pool();
    // The service builds a lazy sqlx pool of its own, and sqlx spawns that
    // pool's maintenance task at construction, so it is built inside the
    // runtime rather than beside it.
    let svc = rt.block_on(async {
        Arc::new(FerroEhrService::new(
            &ferroehr::db::domain::DomainPools::from_shared(&pool),
        ))
    });
    let corpus = rt.block_on(seed(&svc, &pool, class));

    let groups = vec![
        json!({ "name": "storage_commit",
                "operations": bench_commit(c, &rt, &svc, &pool, &corpus) }),
        json!({ "name": "storage_read",
                "operations": bench_read(c, &rt, &svc, &pool, &corpus) }),
        json!({ "name": "storage_query",
                "operations": bench_query(c, &rt, &svc, &pool, &corpus) }),
        json!({ "name": "storage_paths",
                "operations": bench_paths(c, &rt, &svc, &pool) }),
        json!({ "name": "storage_aql",
                "operations": bench_aql(c, &rt, &svc, &pool, &corpus) }),
        json!({ "name": "storage_lifecycle",
                "operations": bench_lifecycle(c, &rt, &svc, &pool, &corpus) }),
        // Last, since it adds compositions to the store the others measure.
        json!({ "name": "storage_import",
                "operations": bench_import(c, &rt, &svc, &pool, &corpus) }),
    ];
    let operations: Vec<&Value> = groups
        .iter()
        .filter_map(|group| group.get("operations"))
        .filter_map(Value::as_array)
        .flatten()
        .collect();
    let timed = operations.iter().filter(|op| has_timings(op)).count();
    if timed == 0 {
        println!(
            "storage bench: nothing was measured (profile mode, or a filtered run); \
             the record is left as it was"
        );
        return;
    }

    let postgres_version = rt
        .block_on(sqlx::query_scalar::<_, String>("SELECT version()").fetch_one(&pool))
        .unwrap_or_else(|_| "unknown".to_owned());
    let generation = rt.block_on(generation(&pool));
    let record = json!({
        "schema_generation": generation,
        "postgres_version": postgres_version,
        "bench_class": class.name,
        "cpu_count": std::thread::available_parallelism().map_or(0, std::num::NonZeroUsize::get),
        "memory_bytes": memory_bytes(),
        "measured_at_commit": git_head(),
        "measured_at": jiff::Timestamp::now().to_string(),
        "timings_measured": timed == operations.len(),
        "seed": {
            "ehrs": class.ehrs,
            "compositions": class.compositions,
            "template_id": corpus.template_id,
            "second_template_id": corpus.second_template_id,
            "entry_rm_type": corpus.entry_rm_type,
            "seconds": corpus.seconds,
        },
        "storage": corpus.storage,
        "groups": groups,
        "commit_probe": rt.block_on(commit_probe(&svc, &pool, &corpus)),
        "explain": rt.block_on(explain_population(&pool, &corpus)),
        "relations": rt.block_on(relations(&pool)),
    });
    write_record(&generation, class.name, &record);
}

/// Criterion `Profiler` glue over the `pprof` sampler: start a guard when
/// criterion enters profile mode, render `flamegraph.svg` into the bench's
/// profile directory when it leaves.
struct FlamegraphProfiler {
    frequency: i32,
    guard: Option<pprof::ProfilerGuard<'static>>,
}

impl FlamegraphProfiler {
    const fn new(frequency: i32) -> Self {
        Self {
            frequency,
            guard: None,
        }
    }
}

impl Profiler for FlamegraphProfiler {
    fn start_profiling(&mut self, _benchmark_id: &str, _benchmark_dir: &Path) {
        self.guard = Some(
            pprof::ProfilerGuardBuilder::default()
                .frequency(self.frequency)
                // The unwind-hazard blocklist pprof's docs recommend
                // (<https://docs.rs/pprof/latest/pprof/>).
                .blocklist(&["libc", "libgcc", "pthread", "vdso"])
                .build()
                .expect("the pprof sampler must start"),
        );
    }

    fn stop_profiling(&mut self, benchmark_id: &str, benchmark_dir: &Path) {
        let Some(guard) = self.guard.take() else {
            return;
        };
        let report = guard.report().build().expect("the pprof report must build");
        std::fs::create_dir_all(benchmark_dir).expect("the profile directory must be creatable");
        let path = benchmark_dir.join("flamegraph.svg");
        let file = File::create(&path).expect("the flamegraph file must be creatable");
        // NOTE: #2406 — pprof's `flamegraph` feature pins inferno ^0.11
        // (quick-xml 0.26, RUSTSEC-2026-0194/0195); this is pprof 0.15's own
        // fold, rendered through the direct inferno 0.12 dependency instead.
        let lines: Vec<String> = report
            .data
            .iter()
            .map(|(frames, count)| {
                let mut segments = vec![frames.thread_name_or_id()];
                for frame in frames.frames.iter().rev() {
                    for symbol in frame.iter().rev() {
                        segments.push(symbol.to_string());
                    }
                }
                format!("{} {count}", segments.join(";"))
            })
            .collect();
        if !lines.is_empty() {
            inferno::flamegraph::from_lines(
                &mut inferno::flamegraph::Options::default(),
                lines.iter().map(String::as_str),
                file,
            )
            .expect("the flamegraph must render");
        }
        eprintln!("profiled {benchmark_id}: {}", path.display());
    }
}

criterion_group! {
    name = benches;
    config = Criterion::default().with_profiler(FlamegraphProfiler::new(999));
    targets = storage
}
criterion_main!(benches);
