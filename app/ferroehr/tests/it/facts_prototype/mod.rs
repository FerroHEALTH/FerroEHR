// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The measurement prototype of design C's facts table (#7706): its size and
//! build cost on the IPS and vital-signs compositions, the commit WAL with
//! facts and no node rows, and the single-EHR AQL statements evaluated over
//! facts against today's engine, results compared row for row. A prototype
//! for a decision, never merged; every test is ignored and runs only by name:
//!
//! ```text
//! FACTS_OUT=<dir> FERROEHR_TEST_PG_URL=<own server> \
//!   cargo test -p ferroehr --test it facts_prototype -- --ignored --nocapture
//! ```
//!
//! No openEHR spec governs storage or evaluation strategy: our own design.

mod eval;
mod format;

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::time::Instant;

use serde_json::{Value, json};
use sqlx::{Connection as _, PgConnection, PgPool};

use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::storage::compact::RootIdentity;
use ferroehr::storage::render::index::render;
use ferroehr::storage::render::nodes::stored_nodes;

use self::eval::{STATEMENTS, Statement, Stored, evaluate, needs_body};
use self::format::Facts;

/// The executions of each statement whose CPU is counted: `FACTS_RUNS`, 400
/// by default.
fn runs() -> u32 {
    std::env::var("FACTS_RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(400)
}

/// The executions before counting.
const WARM: u32 = 10;

fn out_dir() -> PathBuf {
    let dir = PathBuf::from(std::env::var("FACTS_OUT").expect("FACTS_OUT names the output dir"));
    std::fs::create_dir_all(&dir).expect("the output dir");
    dir
}

/// This process's user and system CPU, microseconds.
fn process_cpu() -> i64 {
    let usage = nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_SELF)
        .expect("getrusage");
    let us = |t: nix::sys::time::TimeVal| t.tv_sec() * 1_000_000 + i64::from(t.tv_usec());
    us(usage.user_time()) + us(usage.system_time())
}

/// The CPU of every backend of the test database but `watcher`'s own, in
/// clock ticks (utime + stime of `/proc/<pid>/stat`).
async fn backend_ticks(watcher: &mut PgConnection) -> i64 {
    let stats: Vec<String> = sqlx::query_scalar(
        "SELECT pg_read_file('/proc/' || pid || '/stat') FROM pg_stat_activity \
          WHERE datname = current_database() AND pid <> pg_backend_pid() \
            AND backend_type = 'client backend'",
    )
    .fetch_all(&mut *watcher)
    .await
    .expect("the backends' /proc stat reads");
    stats
        .iter()
        .map(|s| {
            let after = s.rsplit_once(") ").map_or("", |(_, rest)| rest);
            let fields: Vec<&str> = after.split(' ').collect();
            // NOTE: proc(5), utime and stime are fields 14 and 15, the 12th and 13th after `comm`.
            fields[11].parse::<i64>().unwrap_or(0) + fields[12].parse::<i64>().unwrap_or(0)
        })
        .sum()
}

async fn reset_statements(pool: &PgPool) {
    sqlx::query(
        "SELECT pg_stat_statements_reset(0, (SELECT oid FROM pg_database \
         WHERE datname = current_database()), 0)",
    )
    .execute(pool)
    .await
    .expect("the statement statistics reset");
}

/// The buffers and the execution and planning milliseconds of the statements
/// since the last reset, but this harness's own.
async fn statements(pool: &PgPool) -> (i64, f64, i64) {
    sqlx::query_as(
        "SELECT COALESCE(sum(shared_blks_hit + shared_blks_read), 0)::bigint, \
                COALESCE(sum(total_exec_time + total_plan_time), 0)::float8, \
                COALESCE(sum(calls), 0)::bigint \
           FROM pg_stat_statements \
          WHERE toplevel AND dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
            AND query NOT LIKE '%pg_stat_statements%' AND query NOT LIKE '%facts_harness%'",
    )
    .fetch_one(pool)
    .await
    .expect("the statement statistics read")
}

/// One side's measures over [`RUNS`] executions.
#[derive(Debug, Default, Clone, Copy)]
struct Cost {
    server_us: f64,
    postgres_us: f64,
    statement_ms: f64,
    buffers: f64,
    calls: f64,
}

impl Cost {
    fn total_us(self) -> f64 {
        self.server_us + self.postgres_us
    }
}

/// The CPU, the statement time and the buffers of `RUNS` calls of `run`.
async fn measure<F: AsyncFnMut()>(pool: &PgPool, watcher: &mut PgConnection, mut run: F) -> Cost {
    for _ in 0..WARM {
        run().await;
    }
    reset_statements(pool).await;
    let ticks = backend_ticks(watcher).await;
    let cpu = process_cpu();
    for _ in 0..runs() {
        run().await;
    }
    let cpu = process_cpu() - cpu;
    let ticks = backend_ticks(watcher).await - ticks;
    let (buffers, ms, calls) = statements(pool).await;
    let runs = f64::from(runs());
    // NOTE: the server image's kernel counts 100 ticks a second (sysconf CLK_TCK).
    Cost {
        server_us: cpu as f64 / runs,
        postgres_us: ticks as f64 * 10_000.0 / runs,
        statement_ms: ms / runs,
        buffers: buffers as f64 / runs,
        calls: calls as f64 / runs,
    }
}

/// The three ways the version row stores its facts: compressed by
/// PostgreSQL (lz4) and moved out of line past the TOAST threshold, compressed
/// and kept in the heap row while it fits, and uncompressed out of line.
const VARIANTS: [(&str, &str); 4] = [
    ("lz4 toast", "facts_proto.version_lz4"),
    ("lz4 inline", "facts_proto.version_main"),
    ("raw toast", "facts_proto.version_raw"),
    (
        "lz4 toast, pruned by archetype",
        "facts_proto.version_pruned",
    ),
];

/// The table whose rows carry the archetype list a read prunes by.
const PRUNED: &str = "facts_proto.version_pruned";

const FACTS_TABLES: &str = "CREATE SCHEMA facts_proto; \
    CREATE TABLE facts_proto.version_lz4 ( \
        vo_id uuid NOT NULL, sys_version integer NOT NULL, ehr_id uuid NOT NULL, \
        body bytea, facts bytea COMPRESSION lz4 NOT NULL, \
        PRIMARY KEY (vo_id, sys_version)); \
    CREATE TABLE facts_proto.version_main (LIKE facts_proto.version_lz4 INCLUDING ALL); \
    ALTER TABLE facts_proto.version_main ALTER COLUMN facts SET STORAGE MAIN; \
    CREATE TABLE facts_proto.version_raw (LIKE facts_proto.version_lz4 INCLUDING ALL); \
    ALTER TABLE facts_proto.version_raw ALTER COLUMN facts SET STORAGE EXTERNAL; \
    CREATE TABLE facts_proto.version_pruned (LIKE facts_proto.version_lz4 INCLUDING ALL); \
    ALTER TABLE facts_proto.version_pruned ADD COLUMN entries text[] NOT NULL";

/// Fills the facts tables from the stored body of every current composition
/// version, as the migration path would: each body read back, rendered and
/// checked byte for byte against what is stored, its facts built.
async fn fill_facts(pool: &PgPool) -> (usize, usize) {
    sqlx::raw_sql(FACTS_TABLES)
        .execute(pool)
        .await
        .expect("the facts tables");
    let rows: Vec<(uuid::Uuid, i32, uuid::Uuid, Vec<u8>)> = sqlx::query_as(
        "SELECT /* facts_harness */ v.vo_id, v.sys_version, v.ehr_id, v.body \
           FROM clinical.vo_head h JOIN clinical.version_hot v \
             ON v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version \
          WHERE h.kind = 'COMPOSITION' AND v.body IS NOT NULL",
    )
    .fetch_all(pool)
    .await
    .expect("the current versions read");
    let count = rows.len();
    let mut bytes = 0;
    for (vo, sys, ehr, gzip) in rows {
        let mut text = Vec::new();
        flate2::read::GzDecoder::new(gzip.as_slice())
            .read_to_end(&mut text)
            .expect("a gzip body");
        let value: Value = serde_json::from_slice(&text).expect("canonical JSON");
        let rendered = render(&value).expect("the body renders");
        assert_eq!(
            rendered.text().as_bytes(),
            text.as_slice(),
            "the stored text is the rendering, so the facts' byte ranges index it"
        );
        let facts = format::build(&rendered);
        Facts::new(&facts, Some(text.len())).expect("the built facts validate");
        bytes += facts.len();
        let view = Facts::new(&facts, None).expect("valid facts");
        let mut entries: Vec<String> = Vec::new();
        for n in 0..view.len() {
            if let Some(archetype) = view.string(view.archetype(n))
                && archetype.starts_with("openehr-")
            {
                entries.push(archetype.to_owned());
                entries.push(view.string(view.rm_type(n)).unwrap_or_default().to_owned());
            }
        }
        entries.sort();
        entries.dedup();
        for (_, table) in VARIANTS {
            let extra = if table == PRUNED { ", $6" } else { "" };
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT /* facts_harness */ INTO {table} VALUES ($1, $2, $3, $4, $5{extra})"
            )))
            .bind(vo)
            .bind(sys)
            .bind(ehr)
            .bind(&gzip)
            .bind(&facts)
            .bind(&entries)
            .execute(pool)
            .await
            .expect("the facts row");
        }
    }
    for (_, table) in VARIANTS {
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "VACUUM (FULL, ANALYZE) {table}"
        )))
        .execute(pool)
        .await
        .expect("the facts table settles");
    }
    (count, bytes)
}

/// The facts read of one EHR's current compositions: one statement over the
/// head and the version row, the body only when the statement reads past the
/// facts.
async fn read_facts(pool: &PgPool, table: &str, statement: &Statement, ehr: EhrId) -> Vec<Stored> {
    let body = if needs_body(statement) {
        "f.body"
    } else {
        "NULL::bytea"
    };
    let prune = match statement.entry {
        Some((rm_type, archetype)) if table == PRUNED => archetype.unwrap_or(rm_type).to_owned(),
        _ => String::new(),
    };
    let filter = if prune.is_empty() {
        "$2 = ''"
    } else {
        "$2 = ANY (f.entries)"
    };
    let rows: Vec<(Vec<u8>, Option<Vec<u8>>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT f.facts, {body} FROM clinical.vo_head h JOIN {table} f \
           ON f.vo_id = h.vo_id AND f.sys_version = h.trunk_head_sys_version \
          WHERE h.ehr_id = $1 AND h.kind = 'COMPOSITION' AND {filter}"
    )))
    .bind(ehr.0)
    .bind(prune)
    .fetch_all(pool)
    .await
    .expect("the facts read");
    rows.into_iter()
        .map(|(facts, body)| Stored { facts, body })
        .collect()
}

/// The request of `statement` over `ehr`, as cdr-benchmark sends it.
fn request(statement: &Statement, ehr: EhrId) -> AqlQueryRequest {
    AqlQueryRequest {
        fetch: statement.fetch,
        parameters: [("ehr_uid".to_owned(), Value::String(ehr.0.to_string()))].into(),
        ..AqlQueryRequest::default()
    }
}

async fn today_rows(svc: &FerroEhrService, statement: &Statement, ehr: EhrId) -> Vec<Value> {
    svc.execute_aql(statement.aql, None, &request(statement, ehr))
        .await
        .unwrap_or_else(|e| panic!("{}: {e:?}", statement.name))
        .result_set
        .to_value()
        .expect("the result set serializes")["rows"]
        .as_array()
        .cloned()
        .expect("a rows array")
}

/// The facts side of one request: parse the AQL text as the engine does, read
/// the facts, evaluate, and shape the rows as the result set's.
async fn facts_rows(pool: &PgPool, table: &str, statement: &Statement, ehr: EhrId) -> Vec<Value> {
    let parsed = openehr_query::parser::parse_str(statement.aql);
    std::hint::black_box(&parsed);
    let stored = read_facts(pool, table, statement, ehr).await;
    evaluate(statement, &stored)
        .into_iter()
        .map(Value::Array)
        .collect()
}

/// Whether two answers are the same: the same rows in the same order, or,
/// where rows tie on the sort key, the same rows in another order.
fn same(today: &[Value], facts: &[Value]) -> bool {
    if today == facts {
        return true;
    }
    let sorted = |rows: &[Value]| {
        let mut r: Vec<String> = rows.iter().map(Value::to_string).collect();
        r.sort();
        r
    };
    sorted(today) == sorted(facts)
}

fn cost_json(c: Cost) -> Value {
    json!({"server_us": c.server_us, "postgres_us": c.postgres_us, "total_us": c.total_us(),
           "statement_ms": c.statement_ms, "buffers": c.buffers, "calls": c.calls})
}

/// Single-EHR AQL over facts against today's engine: identical answers, and
/// the CPU of the server and PostgreSQL, the statement time and the buffers
/// a request.
#[tokio::test(flavor = "current_thread")]
#[ignore = "the design C prototype (#7706): run by name against an own server"]
async fn facts_prototype_aql() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements");
    let ehr = Box::pin(crate::aql_single_ehr_buffers::seeded(&svc, &pool)).await;
    let (versions, facts_bytes) = fill_facts(&pool).await;
    let sizes: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT /* facts_harness */ c.relname::text, pg_relation_size(c.oid), \
                pg_total_relation_size(c.oid) FROM pg_class c \
          WHERE c.relnamespace = 'facts_proto'::regnamespace AND c.relkind = 'r' ORDER BY 1",
    )
    .fetch_all(&pool)
    .await
    .expect("the facts table sizes");
    let mut watcher = PgConnection::connect(db.url())
        .await
        .expect("the watcher connection");
    let mut report = String::new();
    let mut record = Vec::new();
    writeln!(
        report,
        "{versions} current composition versions, {facts_bytes} facts bytes, {} runs a statement; \
         table sizes (heap, total incl. TOAST and body) {sizes:?}\n\n\
         | statement | rows | side | identical | server µs | PostgreSQL µs | total µs | statement ms | buffers | eval µs | today total / side total |\n\
         |---|---:|---|---|---:|---:|---:|---:|---:|---:|---:|",
        runs()
    )
    .expect("a String");
    for statement in &STATEMENTS {
        let today = today_rows(&svc, statement, ehr).await;
        let request = request(statement, ehr);
        let before = measure(&pool, &mut watcher, async || {
            svc.execute_aql(statement.aql, None, &request)
                .await
                .expect("today's engine");
        })
        .await;
        writeln!(
            report,
            "| {} | {} | today | | {:.0} | {:.0} | {:.0} | {:.3} | {:.0} | | |",
            statement.name,
            today.len(),
            before.server_us,
            before.postgres_us,
            before.total_us(),
            before.statement_ms,
            before.buffers,
        )
        .expect("a String");
        let mut sides = serde_json::Map::new();
        sides.insert("today".to_owned(), cost_json(before));
        for (label, table) in VARIANTS {
            let facts = facts_rows(&pool, table, statement, ehr).await;
            let identical = same(&today, &facts);
            if !identical || today != facts {
                eprintln!(
                    "{} ({label}): identical {identical}\ntoday {}\nfacts {}",
                    statement.name,
                    serde_json::to_string(&today).expect("json"),
                    serde_json::to_string(&facts).expect("json")
                );
            }
            let stored = read_facts(&pool, table, statement, ehr).await;
            let (eval_ns, _, _) = timed(|| evaluate(statement, &stored));
            let after = measure(&pool, &mut watcher, async || {
                std::hint::black_box(facts_rows(&pool, table, statement, ehr).await);
            })
            .await;
            writeln!(
                report,
                "| {} | {} | facts, {label} | {} | {:.0} | {:.0} | {:.0} | {:.3} | {:.0} | {:.0} | {:.2} |",
                statement.name,
                facts.len(),
                if today == facts { "yes" } else if identical { "yes, ties reordered" } else { "NO" },
                after.server_us,
                after.postgres_us,
                after.total_us(),
                after.statement_ms,
                after.buffers,
                eval_ns as f64 / 1000.0,
                before.total_us() / after.total_us(),
            )
            .expect("a String");
            let mut side = cost_json(after);
            side["identical"] = json!(identical);
            side["exact_order"] = json!(today == facts);
            side["eval_us"] = json!(eval_ns as f64 / 1000.0);
            sides.insert(label.to_owned(), side);
        }
        record.push(json!({"statement": statement.name, "rows": today.len(), "sides": sides}));
    }
    eprintln!("{report}");
    let dir = out_dir();
    std::fs::write(dir.join("aql.md"), &report).expect("the report");
    std::fs::write(
        dir.join("aql.json"),
        serde_json::to_vec_pretty(&record).expect("json"),
    )
    .expect("the record");
}

/// The median of `RUNS` timings of `f`, nanoseconds, and its allocations.
fn timed<T>(mut f: impl FnMut() -> T) -> (u128, u64, u64) {
    let info = allocation_counter::measure(|| {
        std::hint::black_box(f());
    });
    let mut each: Vec<u128> = (0..200)
        .map(|_| {
            let started = Instant::now();
            std::hint::black_box(f());
            started.elapsed().as_nanos()
        })
        .collect();
    each.sort_unstable();
    (each[100], info.count_total, info.bytes_total)
}

/// The WAL each relation took between two LSNs, by the first block each record
/// names, and the whole range.
async fn wal_by_relation(pool: &PgPool, from: &str, to: &str) -> (i64, Vec<(String, i64)>) {
    // NOTE: PostgreSQL 19, "pg_walinspect": only flushed WAL is read, and the server runs with
    // synchronous_commit off, so a flushed message flushes the measured range first.
    sqlx::raw_sql(
        "SELECT /* facts_harness */ pg_logical_emit_message(false, 'facts', 'flush', true)",
    )
    .execute(pool)
    .await
    .expect("the WAL flushes");
    let total: i64 =
        sqlx::query_scalar("SELECT /* facts_harness */ ($2::pg_lsn - $1::pg_lsn)::bigint")
            .bind(from)
            .bind(to)
            .fetch_one(pool)
            .await
            .expect("the WAL span");
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT /* facts_harness */ coalesce(c.relname, '(no relation)'), sum(r.record_length)::bigint \
           FROM pg_get_wal_records_info($1::pg_lsn, $2::pg_lsn) r \
           LEFT JOIN LATERAL (SELECT relfilenode FROM pg_get_wal_block_info($1::pg_lsn, $2::pg_lsn) b \
                               WHERE b.start_lsn = r.start_lsn ORDER BY block_id LIMIT 1) b ON true \
           LEFT JOIN pg_class c ON pg_relation_filenode(c.oid) = b.relfilenode \
          GROUP BY 1 ORDER BY 2 DESC",
    )
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .expect("pg_walinspect reads");
    (total, rows)
}

async fn lsn(pool: &PgPool) -> String {
    sqlx::query_scalar("SELECT /* facts_harness */ pg_current_wal_insert_lsn()::text")
        .fetch_one(pool)
        .await
        .expect("the LSN")
}

/// The facts of one composition against its node rows: sizes, build time and
/// allocations, and the WAL of its commit today and of its version row with
/// facts in a scratch table.
#[tokio::test(flavor = "current_thread")]
#[ignore = "the design C prototype (#7706): run by name against an own server"]
async fn facts_prototype_size_build_wal() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_walinspect")
        .execute(&pool)
        .await
        .expect("pg_walinspect");
    let ips_text = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
            "../../crates/openehr-its/tests/vendor/openehr_sdk/composition/canonical_json/ips_canonical.json",
        ),
    )
    .expect("the IPS composition");
    let ips: Value = serde_json::from_str(&ips_text).expect("IPS JSON");
    let ips_opt = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/openehr-its/tests/fixtures/sdk/ips.v0.opt"),
    )
    .expect("the IPS template");
    svc.template_adl14_upload(&ips_opt)
        .await
        .expect("the IPS template uploads");
    let vitals = crate::fixtures::ckm_example(&svc, "vital-signs").await;
    let dir = out_dir();
    let mut report = String::new();
    let mut record = Vec::new();
    sqlx::raw_sql(
        "CREATE SCHEMA facts_scratch; \
         CREATE TABLE facts_scratch.version_row (LIKE clinical.version_hot INCLUDING ALL); \
         CREATE TABLE facts_scratch.version_row_c (LIKE clinical.version_hot INCLUDING ALL); \
         ALTER TABLE facts_scratch.version_row_c ADD COLUMN facts bytea COMPRESSION lz4",
    )
    .execute(&pool)
    .await
    .expect("the scratch tables");
    for (label, body) in [("ips", &ips), ("vital-signs", &vitals)] {
        let composition: openehr_rm::prelude::Composition =
            openehr_its::json::from_canonical_value(body).expect("the RM composition");
        let rendered = render(&composition).expect("the composition renders");
        let root = RootIdentity {
            version_uid: "0192e2a4-7c1d-7d8e-9f00-000000000001::ferroehr::1",
            template_id: None,
        };
        let rows = stored_nodes(&rendered, &root).expect("the node rows");
        let facts = format::build(&rendered);
        let view = Facts::new(&facts, Some(rendered.text().len())).expect("valid facts");
        assert_eq!(view.len() as usize, rows.len(), "one fact a node row");
        for (n, row) in rows.iter().enumerate() {
            let n = u32::try_from(n).expect("a node");
            assert_eq!(
                view.hi(n),
                u32::try_from(row.num_cap).expect("cap"),
                "{label} node {n}"
            );
            assert_eq!(
                view.parent(n),
                u32::try_from(row.parent_num).expect("parent")
            );
        }
        std::fs::write(dir.join(format!("{label}.facts")), &facts).expect("the facts file");
        let (nodes_ns, nodes_allocs, nodes_bytes) = timed(|| stored_nodes(&rendered, &root));
        let (facts_ns, facts_allocs, facts_bytes) = timed(|| format::build(&rendered));
        let (validate_ns, validate_allocs, _) =
            timed(|| Facts::new(&facts, Some(rendered.text().len())).map(|f| f.len()));
        let (render_ns, _, _) = timed(|| render(&composition).map(|r| r.text().len()));
        let gzip = {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(rendered.text().as_bytes()).expect("gzip");
            e.finish().expect("gzip")
        };

        // Today's commit, through the service.
        let ehr = crate::fixtures::create_ehr(&svc).await;
        sqlx::raw_sql("CHECKPOINT")
            .execute(&pool)
            .await
            .expect("checkpoint");
        let from = lsn(&pool).await;
        let created = svc
            .create_composition(ehr, crate::fixtures::uv(body, "249", None))
            .await
            .expect("the commit");
        let to = lsn(&pool).await;
        let (commit_total, commit_rels) = wal_by_relation(&pool, &from, &to).await;
        let node_wal: i64 = commit_rels
            .iter()
            .filter(|(r, _)| r.contains("node"))
            .map(|(_, b)| b)
            .sum();
        let version_wal: i64 = commit_rels
            .iter()
            .filter(|(r, _)| r.contains("version_hot") || r.starts_with("pg_toast"))
            .map(|(_, b)| b)
            .sum();
        let vo = created.vo_id.0;
        let node_rows: (i64, i64) = sqlx::query_as(
            "SELECT /* facts_harness */ count(*), sum(pg_column_size(n.*))::bigint \
               FROM clinical.node_hot n WHERE n.vo_id = $1",
        )
        .bind(vo)
        .fetch_one(&pool)
        .await
        .expect("the node rows");

        // The version row alone, and with facts, into the scratch tables.
        sqlx::raw_sql("CHECKPOINT")
            .execute(&pool)
            .await
            .expect("checkpoint");
        let a = lsn(&pool).await;
        let columns: String = sqlx::query_scalar(
            "SELECT /* facts_harness */ string_agg(quote_ident(attname), ', ' ORDER BY attnum) \
               FROM pg_attribute WHERE attrelid = 'clinical.version_hot'::regclass \
                AND attnum > 0 AND NOT attisdropped AND attgenerated = ''",
        )
        .fetch_one(&pool)
        .await
        .expect("the version columns");
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT /* facts_harness */ INTO facts_scratch.version_row ({columns}) \
             SELECT {columns} FROM clinical.version_hot WHERE vo_id = $1"
        )))
        .bind(vo)
        .execute(&pool)
        .await
        .expect("the version row copy");
        let b = lsn(&pool).await;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT /* facts_harness */ INTO facts_scratch.version_row_c ({columns}, facts) \
             SELECT {columns}, $2 FROM clinical.version_hot WHERE vo_id = $1"
        )))
        .bind(vo)
        .bind(&facts)
        .execute(&pool)
        .await
        .expect("the version row with facts");
        let c = lsn(&pool).await;
        let (row_total, _) = wal_by_relation(&pool, &a, &b).await;
        let (row_c_total, row_c_rels) = wal_by_relation(&pool, &b, &c).await;
        let stored: (i32, i32, i32) = sqlx::query_as(
            "SELECT /* facts_harness */ pg_column_size(facts), length(facts), \
                    pg_column_size(body) FROM facts_scratch.version_row_c WHERE vo_id = $1",
        )
        .bind(vo)
        .fetch_one(&pool)
        .await
        .expect("the stored sizes");
        let estimate = commit_total - node_wal + (row_c_total - row_total);

        let line = json!({
            "composition": label,
            "body_bytes": rendered.text().len(),
            "body_gzip_bytes": gzip.len(),
            "nodes": rows.len(),
            "facts_bytes": facts.len(),
            "facts_bytes_per_node": facts.len() as f64 / rows.len() as f64,
            "facts_stored_lz4_bytes": stored.0,
            "node_rows_heap_bytes": node_rows.1,
            "node_rows": node_rows.0,
            "render_ns_median": render_ns,
            "node_rows_build_ns_median": nodes_ns,
            "node_rows_build_allocations": nodes_allocs,
            "node_rows_build_alloc_bytes": nodes_bytes,
            "facts_build_ns_median": facts_ns,
            "facts_build_allocations": facts_allocs,
            "facts_build_alloc_bytes": facts_bytes,
            "facts_validate_ns_median": validate_ns,
            "facts_validate_allocations": validate_allocs,
            "commit_wal_today": commit_total,
            "commit_wal_today_node_relations": node_wal,
            "commit_wal_today_version_relations": version_wal,
            "commit_wal_today_by_relation": commit_rels,
            "scratch_version_row_wal": row_total,
            "scratch_version_row_with_facts_wal": row_c_total,
            "scratch_version_row_with_facts_by_relation": row_c_rels,
            "commit_wal_estimate_design_c": estimate,
        });
        writeln!(
            report,
            "{}",
            serde_json::to_string_pretty(&line).expect("json")
        )
        .expect("a String");
        record.push(line);
    }
    eprintln!("{report}");
    std::fs::write(
        dir.join("size_build_wal.json"),
        serde_json::to_vec_pretty(&record).expect("json"),
    )
    .expect("the record");
}
