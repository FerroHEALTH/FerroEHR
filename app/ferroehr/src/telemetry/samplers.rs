// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Background metric samplers: the DB pool gauges, the database's buffer
//! counters, the tokio runtime gauges (stable `Handle::metrics()` subset), and
//! the periodic Prometheus recorder upkeep.

use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry::metrics::Meter;
use sqlx::PgPool;
use tokio::task::JoinHandle;

use super::metrics::{
    DB_BUFFER_BLOCKS, DB_POOL_CONNECTIONS, PROCESS_RESIDENT_MEMORY, TOKIO_ALIVE_TASKS,
    TOKIO_GLOBAL_QUEUE_DEPTH, TOKIO_WORKERS,
};

/// How often the sampler reads gauges + runs recorder upkeep.
const SAMPLE_INTERVAL: Duration = Duration::from_secs(5);

/// How often the sampler reads the database's buffer counters, one statement
/// per pool.
const BUFFER_INTERVAL: Duration = Duration::from_secs(30);

/// The buffer hits and reads of the pool's database since its statistics were
/// last reset (PostgreSQL 18 docs, 27.2.17 `pg_stat_database`).
const BUFFER_COUNTERS: &str = "SELECT blks_hit, blks_read FROM pg_stat_database \
                               WHERE datname = current_database()";

/// Creates the pool-connections gauge on `meter`.
///
/// The one place [`DB_POOL_CONNECTIONS`] becomes an instrument: same name with a
/// second instrument kind on one meter is an `OpenTelemetry` duplicate-instrument
/// conflict, and the pull surface would then expose whichever stream won.
#[must_use]
pub(super) fn pool_gauge(meter: &Meter) -> opentelemetry::metrics::Gauge<u64> {
    meter
        .u64_gauge(DB_POOL_CONNECTIONS)
        .with_description("Connection pool connections by state")
        .build()
}

/// Creates the buffer-counters gauge on `meter`, the one place
/// [`DB_BUFFER_BLOCKS`] becomes an instrument.
#[must_use]
pub(super) fn buffer_gauge(meter: &Meter) -> opentelemetry::metrics::Gauge<i64> {
    meter
        .i64_gauge(DB_BUFFER_BLOCKS)
        .with_description(
            "Blocks the pool's database found in shared buffers (kind = hit) or read from \
             outside them (kind = read) since its statistics were last reset, from \
             pg_stat_database",
        )
        .build()
}

/// Spawn the background sampler over every pool of `pools`, each under its
/// `pool` label ([`crate::db::pool_name::label`], #5972).
///
/// Returns the task handle so the telemetry guard can abort it on shutdown.
/// The pool and runtime gauges are read every 5 s, the buffer counters every
/// 30 s, all on the `OTel` meter the Prometheus exposition renders.
#[must_use]
pub fn spawn(pools: Vec<PgPool>, meter: Meter) -> JoinHandle<()> {
    tokio::spawn(async move {
        let gauges = OtelGauges::new(&meter);
        let mut ticker = tokio::time::interval(SAMPLE_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut buffers = tokio::time::interval(BUFFER_INTERVAL);
        buffers.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = ticker.tick() => gauges.record(&sample(&pools)),
                _ = buffers.tick() => gauges.record_buffers(&buffer_samples(&pools).await),
            }
        }
    })
}

/// The buffer counters of one pool's database at a sample.
struct BufferSample {
    label: &'static str,
    hit: i64,
    read: i64,
}

/// Reads the buffer counters through an idle connection of each pool.
///
/// A pool with no idle connection is skipped until the next sample, so the
/// read never waits for a connection a request could take.
async fn buffer_samples(pools: &[PgPool]) -> Vec<BufferSample> {
    let mut samples = Vec::with_capacity(pools.len());
    for pool in pools {
        let label = crate::db::pool_name::label(crate::db::pool_name::name_of(pool));
        let Some(mut conn) = pool.try_acquire() else {
            continue;
        };
        match sqlx::query_as::<_, (i64, i64)>(BUFFER_COUNTERS)
            .fetch_one(&mut *conn)
            .await
        {
            Ok((hit, read)) => samples.push(BufferSample { label, hit, read }),
            Err(error) => {
                tracing::warn!(%error, pool = label, "the buffer counters could not be read");
            }
        }
    }
    samples
}

/// The connections of one pool at a sample.
struct PoolSample {
    label: &'static str,
    idle: u64,
    in_use: u64,
}

/// One sampling snapshot (all counts, so the only casts are `u64` → `f64` when
/// feeding the gauge facade).
struct Sample {
    pools: Vec<PoolSample>,
    workers: u64,
    global_queue_depth: u64,
    alive_tasks: u64,
    resident_bytes: Option<u64>,
}

/// Reads the process resident set from `/proc/self/status` (`VmRSS`, kibibytes
/// per proc(5)), `None` where procfs is absent (macOS development hosts).
fn resident_bytes() -> Option<u64> {
    // NOTE: `Result → Option` is the decision here (reliability.md class): no
    // procfs, or a VmRSS line this shape cannot read, means the gauge is
    // legitimately absent on this platform — not a swallowed defect.
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    kib.checked_mul(1024)
}

/// Read the pool + runtime gauges.
#[expect(
    clippy::as_conversions,
    reason = "pool and runtime counts widen exactly: usize is at most 64 bits on \
              every supported target"
)]
fn sample(pools: &[PgPool]) -> Sample {
    let pools = pools
        .iter()
        .map(|pool| {
            let idle = pool.num_idle() as u64;
            PoolSample {
                label: crate::db::pool_name::label(crate::db::pool_name::name_of(pool)),
                idle,
                in_use: u64::from(pool.size()).saturating_sub(idle),
            }
        })
        .collect();

    // `Handle::metrics()` — the stable subset only (unstable-gated counters are
    // omitted, not deferred).
    let rt = tokio::runtime::Handle::current().metrics();
    Sample {
        pools,
        workers: rt.num_workers() as u64,
        global_queue_depth: rt.global_queue_depth() as u64,
        alive_tasks: rt.num_alive_tasks() as u64,
        resident_bytes: resident_bytes(),
    }
}

/// The pool + runtime gauges, on the one meter provider.
struct OtelGauges {
    pool: opentelemetry::metrics::Gauge<u64>,
    workers: opentelemetry::metrics::Gauge<u64>,
    global_queue_depth: opentelemetry::metrics::Gauge<u64>,
    alive_tasks: opentelemetry::metrics::Gauge<u64>,
    resident_memory: opentelemetry::metrics::Gauge<u64>,
    buffers: opentelemetry::metrics::Gauge<i64>,
}

impl OtelGauges {
    fn new(meter: &Meter) -> Self {
        Self {
            pool: pool_gauge(meter),
            workers: meter.u64_gauge(TOKIO_WORKERS).build(),
            global_queue_depth: meter.u64_gauge(TOKIO_GLOBAL_QUEUE_DEPTH).build(),
            alive_tasks: meter.u64_gauge(TOKIO_ALIVE_TASKS).build(),
            resident_memory: meter
                .u64_gauge(PROCESS_RESIDENT_MEMORY)
                .with_description(
                    "Process resident set size; the designed residents are the moka \
                     template/WebTemplate caches, the sqlx pool, the verified-credential \
                     cache and the ATNA audit queue (#2872)",
                )
                .with_unit("By")
                .build(),
            buffers: buffer_gauge(meter),
        }
    }

    fn record_buffers(&self, samples: &[BufferSample]) {
        for sample in samples {
            let name = KeyValue::new("pool", sample.label);
            self.buffers
                .record(sample.hit, &[KeyValue::new("kind", "hit"), name.clone()]);
            self.buffers
                .record(sample.read, &[KeyValue::new("kind", "read"), name]);
        }
    }

    fn record(&self, s: &Sample) {
        for pool in &s.pools {
            let name = KeyValue::new("pool", pool.label);
            self.pool
                .record(pool.idle, &[KeyValue::new("state", "idle"), name.clone()]);
            self.pool
                .record(pool.in_use, &[KeyValue::new("state", "in_use"), name]);
        }
        self.workers.record(s.workers, &[]);
        self.global_queue_depth.record(s.global_queue_depth, &[]);
        self.alive_tasks.record(s.alive_tasks, &[]);
        if let Some(rss) = s.resident_bytes {
            self.resident_memory.record(rss, &[]);
        }
    }
}
