// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Activity page's view of the gauges that say what the CDR does now.
//!
//! The requests in flight (OpenTelemetry semantic conventions
//! `http.server.active_requests`), the database connections in use and idle
//! by pool, and the runtime's tasks, queue and workers, each read as the CDR
//! last sampled it.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::cdr::server::Metric;

/// The gauge of requests in flight.
pub const IN_FLIGHT: &str = "http_server_active_requests";
/// The gauge of database connections by `pool` and `state`.
pub const POOLS: &str = "db_pool_connections";
/// The gauge of the runtime's alive tasks.
pub const TASKS: &str = "tokio_alive_tasks";
/// The gauge of the runtime's global queue depth.
pub const QUEUE: &str = "tokio_global_queue_depth";
/// The gauge of the runtime's worker threads.
pub const WORKERS: &str = "tokio_workers";
/// The gauge of the process's resident memory.
pub const MEMORY: &str = "process_resident_memory_bytes";

/// One database pool's connections.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pool {
    /// The pool's name.
    pub name: String,
    /// The connections in use.
    pub in_use: f64,
    /// The idle connections.
    pub idle: f64,
}

/// The sum of a gauge's samples.
#[must_use]
pub fn total(metric: &Metric) -> f64 {
    metric.measurements.iter().map(|sample| sample.value).sum()
}

/// The connections of each pool, by its `pool` label.
#[must_use]
pub fn pools(metric: &Metric) -> Vec<Pool> {
    let mut pools: BTreeMap<&str, Pool> = BTreeMap::new();
    for sample in &metric.measurements {
        let name = sample.labels.get("pool").map_or("", String::as_str);
        let pool = pools.entry(name).or_insert_with(|| Pool {
            name: name.to_owned(),
            in_use: 0.0,
            idle: 0.0,
        });
        match sample.labels.get("state").map(String::as_str) {
            Some("in_use") => pool.in_use += sample.value,
            Some("idle") => pool.idle += sample.value,
            _ => {}
        }
    }
    pools.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdr::server::Measurement;

    fn sample(pool: &str, state: &str, value: f64) -> Measurement {
        Measurement {
            labels: BTreeMap::from([
                ("pool".to_owned(), pool.to_owned()),
                ("state".to_owned(), state.to_owned()),
            ]),
            value,
        }
    }

    #[test]
    fn the_connections_are_read_by_pool_and_state() {
        let metric = Metric {
            name: POOLS.to_owned(),
            kind: Some("gauge".to_owned()),
            help: None,
            measurements: vec![
                sample("runtime", "in_use", 4.0),
                sample("runtime", "idle", 6.0),
                sample("audit", "idle", 2.0),
            ],
        };
        assert_eq!(
            pools(&metric),
            vec![
                Pool {
                    name: "audit".to_owned(),
                    in_use: 0.0,
                    idle: 2.0
                },
                Pool {
                    name: "runtime".to_owned(),
                    in_use: 4.0,
                    idle: 6.0
                },
            ]
        );
        assert!((total(&metric) - 12.0).abs() < 1e-9);
    }
}
