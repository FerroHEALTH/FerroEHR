// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The instrumented pool acquisition (`ferroehr::db::acquire`) and the
//! background metric samplers (`ferroehr::telemetry::samplers`): the periodic
//! pool/runtime gauge task.
//!
//! Both are exercised against real objects — a migrated `PostgreSQL` 18 from the
//! shared testkit harness and an in-memory `OTel` metric exporter — so no OTLP
//! collector is involved. No openEHR spec governs telemetry — our own
//! design/extension.

use std::collections::BTreeSet;
use std::time::Duration;

use opentelemetry::metrics::MeterProvider;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::data::{
    AggregatedMetrics, MetricData, ResourceMetrics, ScopeMetrics,
};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};

use ferroehr::db::acquire::acquire;
use ferroehr::db::domain::DomainPools;
use ferroehr::telemetry::metrics::{
    DB_BUFFER_BLOCKS, DB_POOL_ACQUIRE_DURATION, DB_POOL_CONNECTIONS, DB_POOL_HOLD_DURATION,
    TOKIO_ALIVE_TASKS, TOKIO_GLOBAL_QUEUE_DEPTH, TOKIO_WORKERS,
};
use ferroehr::telemetry::samplers;

/// The instrument names the exporter has collected so far.
fn exported_names(exporter: &InMemoryMetricExporter) -> Vec<String> {
    let mut names: Vec<String> = exporter
        .get_finished_metrics()
        .expect("finished metrics")
        .iter()
        .flat_map(|rm| {
            rm.scope_metrics()
                .flat_map(|sm| sm.metrics().map(|m| m.name().to_string()))
                .collect::<Vec<_>>()
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// `acquire` hands back a genuine pooled connection — the recording
/// wrapper must not swap in anything the caller cannot query on, and it must
/// leave the pool usable for the next acquisition.
#[tokio::test]
async fn acquire_returns_a_usable_pooled_connection() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();

    {
        let mut conn = acquire(&pool).await.expect("acquire");
        let one: i32 = sqlx::query_scalar("SELECT 1")
            .fetch_one(&mut *conn)
            .await
            .expect("query on the acquired connection");
        assert_eq!(one, 1, "the acquired connection serves queries");
        assert!(pool.size() >= 1, "a real checkout is held on the pool");
    }

    // The guard was a real pool checkout, so the pool keeps serving after it is
    // dropped rather than leaking the connection.
    let mut again = acquire(&pool).await.expect("second acquire");
    let two: i32 = sqlx::query_scalar("SELECT 2")
        .fetch_one(&mut *again)
        .await
        .expect("query on the re-acquired connection");
    assert_eq!(two, 2);
}

/// The wrapper PROPAGATES the pool's failure instead of masking it as a
/// telemetry concern: a pool that cannot connect times out, and the caller sees
/// that `sqlx` error as the acquire failure's driver error.
#[tokio::test]
async fn acquire_propagates_the_pool_error() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(Duration::from_millis(300))
        .connect_lazy("postgres://nobody:nobody@127.0.0.1:1/nonexistent")
        .expect("lazy pool");

    let error = acquire(&pool)
        .await
        .expect_err("an unreachable database cannot be acquired");
    assert!(
        matches!(error.driver(), sqlx::Error::PoolTimedOut),
        "the pool's own error must reach the caller, got {error:?}"
    );
}

/// The spawned sampler records ALL FOUR gauges — the pool state plus the three
/// stable `tokio` runtime counters — on the meter it was handed, and it keeps
/// running until the telemetry guard aborts its handle.
#[tokio::test(flavor = "multi_thread")]
async fn the_sampler_records_the_pool_and_runtime_gauges_until_aborted() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();

    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .with_resource(
            Resource::builder()
                .with_service_name("ferroehr-test")
                .build(),
        )
        .build();

    let handle = samplers::spawn(vec![pool], provider.meter("ferroehr"));

    // The interval fires its first tick immediately, so one sample is due at
    // once; poll rather than assume a scheduling order.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut names = Vec::new();
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
        provider.force_flush().expect("flush");
        names = exported_names(&exporter);
        if names.iter().any(|n| n == DB_POOL_CONNECTIONS) {
            break;
        }
    }

    for instrument in [
        DB_POOL_CONNECTIONS,
        TOKIO_WORKERS,
        TOKIO_GLOBAL_QUEUE_DEPTH,
        TOKIO_ALIVE_TASKS,
    ] {
        assert!(
            names.iter().any(|n| n == instrument),
            "the sampler must record {instrument}, exported: {names:?}"
        );
    }

    // The RSS gauge reads /proc/self/status, so it exists exactly where procfs
    // does: present on Linux (what every deployment runs), absent elsewhere.
    #[cfg(target_os = "linux")]
    assert!(
        names
            .iter()
            .any(|n| n == ferroehr::telemetry::metrics::PROCESS_RESIDENT_MEMORY),
        "the sampler must record the resident-set gauge on Linux, exported: {names:?}"
    );

    // The task is a loop, not a one-shot: it is still running, and the handle
    // the telemetry guard holds is what ends it.
    assert!(!handle.is_finished(), "the sampler runs until aborted");
    handle.abort();
    assert!(
        handle.await.expect_err("aborted").is_cancelled(),
        "aborting the handle stops the sampler"
    );
}

/// The `pool` label values the exporter has collected for the instrument
/// `name`, gauge or histogram.
fn pool_labels(exporter: &InMemoryMetricExporter, name: &str) -> BTreeSet<String> {
    let finished = exporter.get_finished_metrics().expect("finished metrics");
    let mut labels = BTreeSet::new();
    for metric in finished
        .iter()
        .flat_map(ResourceMetrics::scope_metrics)
        .flat_map(ScopeMetrics::metrics)
        .filter(|m| m.name() == name)
    {
        let attributes: Vec<Vec<opentelemetry::KeyValue>> = match metric.data() {
            AggregatedMetrics::U64(MetricData::Gauge(gauge)) => gauge
                .data_points()
                .map(|point| point.attributes().cloned().collect())
                .collect(),
            AggregatedMetrics::F64(MetricData::Histogram(histogram)) => histogram
                .data_points()
                .map(|point| point.attributes().cloned().collect())
                .collect(),
            _ => Vec::new(),
        };
        labels.extend(
            attributes
                .iter()
                .flatten()
                .filter(|kv| kv.key.as_str() == "pool")
                .map(|kv| kv.value.as_str().into_owned()),
        );
    }
    labels
}

/// Every pool metric names the pool it measures: the gauge samples each
/// domain pool, and the acquire wait and the hold of a request are recorded
/// under the pool they were taken from (#5972).
#[tokio::test(flavor = "multi_thread")]
async fn the_pool_metrics_name_each_pool() {
    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .build();
    let meter = provider.meter("ferroehr");
    // NOTE: (#5972) installed before the harness's first acquire, which would install the global meter.
    ferroehr::telemetry::metrics::init(&meter);
    let db = testkit::db().await.expect("testkit database");
    let pools = DomainPools::from_shared(&db.pool());
    ferroehr::db::acquire::request_scope(async {
        for pool in [&pools.clinical, &pools.party, &pools.audit] {
            let mut conn = acquire(pool).await.expect("acquire");
            sqlx::query("SELECT 1")
                .execute(&mut *conn)
                .await
                .expect("a statement on the connection");
        }
    })
    .await;
    let handle = samplers::spawn(
        vec![
            pools.clinical.clone(),
            pools.party.clone(),
            pools.audit.clone(),
        ],
        meter,
    );
    let every: BTreeSet<String> = ["audit", "clinical", "party"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
        provider.force_flush().expect("flush");
        if pool_labels(&exporter, DB_POOL_CONNECTIONS) == every {
            break;
        }
    }
    handle.abort();
    for name in [
        DB_POOL_CONNECTIONS,
        DB_POOL_ACQUIRE_DURATION,
        DB_POOL_HOLD_DURATION,
    ] {
        assert_eq!(
            pool_labels(&exporter, name),
            every,
            "{name} names each pool"
        );
    }
}

/// The `(kind, value)` points the exporter has collected for the buffer
/// counters, latest export last.
fn buffer_points(exporter: &InMemoryMetricExporter) -> Vec<(String, i64)> {
    let finished = exporter.get_finished_metrics().expect("finished metrics");
    let mut points = Vec::new();
    for metric in finished
        .iter()
        .flat_map(ResourceMetrics::scope_metrics)
        .flat_map(ScopeMetrics::metrics)
        .filter(|m| m.name() == DB_BUFFER_BLOCKS)
    {
        if let AggregatedMetrics::I64(MetricData::Gauge(gauge)) = metric.data() {
            for point in gauge.data_points() {
                let kind = point
                    .attributes()
                    .find(|kv| kv.key.as_str() == "kind")
                    .map(|kv| kv.value.as_str().into_owned())
                    .expect("every buffer point carries its kind");
                points.push((kind, point.value()));
            }
        }
    }
    points
}

/// The sampler reads the database's `blks_hit` and `blks_read` from
/// `pg_stat_database` through an idle connection and records both under
/// `kind`; a read the test makes first shows up as hits.
#[tokio::test(flavor = "multi_thread")]
async fn the_sampler_records_the_buffer_hits_and_reads() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    {
        // An idle connection for the sampler, and buffer traffic to count.
        let mut conn = acquire(&pool).await.expect("acquire");
        sqlx::query("SELECT count(*) FROM pg_class")
            .execute(&mut *conn)
            .await
            .expect("a read on the connection");
    }
    // The sampler skips a pool with no idle connection until its next buffer tick, 30 s on
    // (#7807), and sqlx gives the connection back in a task of its own.
    for _ in 0..500 {
        if pool.num_idle() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(pool.num_idle() > 0, "the read's connection is idle again");

    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .build();
    let handle = samplers::spawn(vec![pool], provider.meter("ferroehr"));

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut points = Vec::new();
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
        provider.force_flush().expect("flush");
        points = buffer_points(&exporter);
        if points.iter().any(|(kind, _)| kind == "hit") {
            break;
        }
    }
    handle.abort();

    let kinds: BTreeSet<&str> = points.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(
        kinds,
        BTreeSet::from(["hit", "read"]),
        "the sampler records both buffer counters: {points:?}"
    );
    assert!(
        points
            .iter()
            .any(|(kind, value)| kind == "hit" && *value > 0),
        "the database's reads found blocks in shared buffers: {points:?}"
    );
    assert!(
        points.iter().all(|(_, value)| *value >= 0),
        "a counter is never negative: {points:?}"
    );
}
