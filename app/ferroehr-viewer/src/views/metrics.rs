// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Metrics page's view of the values the CDR exports.
//!
//! Requests, errors and the slowest routes come from the request duration
//! histogram (OpenTelemetry semantic conventions `http.server.request.duration`),
//! read from its buckets alone: each bucket carries its `le` bound, and its
//! `+Inf` bucket counts every request. Every gauge is listed with its value.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::cdr::server::{Measurement, Metric};

/// The Prometheus name of the request duration histogram.
const DURATION: &str = "http_server_request_duration_seconds";

/// How many routes the page shows, the slowest first.
const SHOWN_ROUTES: usize = 8;

/// A quantile read from a histogram's buckets.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Quantile {
    /// The duration in seconds.
    pub seconds: f64,
    /// Whether it lies in the `+Inf` bucket, so all the buckets say is that it
    /// is longer than `seconds`, their highest finite bound.
    pub over: bool,
}

/// One route's calls and latency.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Route {
    /// The HTTP method.
    pub method: String,
    /// The route template.
    pub template: String,
    /// The requests since the CDR started.
    pub calls: f64,
    /// The median duration in seconds, read from the buckets.
    pub p50: Option<Quantile>,
    /// The 95th percentile duration in seconds, read from the buckets.
    pub p95: Option<Quantile>,
}

/// The traffic since the CDR started.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Traffic {
    /// Every request.
    pub requests: f64,
    /// The requests answered with a 5xx status.
    pub errors: f64,
    /// The slowest routes by their 95th percentile.
    pub routes: Vec<Route>,
}

/// One gauge sample.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Gauge {
    /// The metric's name.
    pub name: String,
    /// Its help text.
    pub help: Option<String>,
    /// Its labels as `name=value`, the exporter's own left out.
    pub labels: String,
    /// The value.
    pub value: f64,
}

/// What the Metrics page shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Metrics {
    /// The traffic, when the CDR exports the duration histogram.
    pub traffic: Option<Traffic>,
    /// Every gauge sample.
    pub gauges: Vec<Gauge>,
}

impl From<Vec<Metric>> for Metrics {
    fn from(metrics: Vec<Metric>) -> Self {
        let traffic = metrics
            .iter()
            .find(|metric| metric.name == DURATION)
            .map(|metric| traffic(&metric.measurements));
        let gauges = metrics
            .iter()
            .filter(|metric| metric.kind.as_deref() == Some("gauge"))
            .flat_map(|metric| {
                metric.measurements.iter().map(|sample| Gauge {
                    name: metric.name.clone(),
                    help: metric.help.clone(),
                    labels: shown(&sample.labels),
                    value: sample.value,
                })
            })
            .collect();
        Self { traffic, gauges }
    }
}

/// The labels a person reads, as `name=value`, the exporter's own left out.
fn shown(labels: &BTreeMap<String, String>) -> String {
    labels
        .iter()
        .filter(|(name, _)| !name.starts_with("otel_"))
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A bucket bound as a key that sorts as the bound does: the bit pattern of a
/// non-negative float orders as its value, `+Inf` last.
fn bound(le: &str) -> Option<u64> {
    let value = if le == "+Inf" {
        f64::INFINITY
    } else {
        le.parse::<f64>().ok()?
    };
    (value >= 0.0).then(|| value.to_bits())
}

/// The traffic read from the histogram's bucket samples.
fn traffic(samples: &[Measurement]) -> Traffic {
    let mut buckets: BTreeMap<(String, String), BTreeMap<u64, f64>> = BTreeMap::new();
    let mut errors = 0.0;
    for sample in samples {
        // NOTE: a sample without a bucket bound is the histogram's sum or count, read through the buckets.
        let Some(le) = sample.labels.get("le").and_then(|le| bound(le)) else {
            continue;
        };
        let label = |name: &str| sample.labels.get(name).cloned().unwrap_or_default();
        let route = (label("http_request_method"), label("http_route"));
        *buckets.entry(route).or_default().entry(le).or_default() += sample.value;
        if le == f64::INFINITY.to_bits()
            && sample
                .labels
                .get("http_response_status_code")
                .is_some_and(|status| status.starts_with('5'))
        {
            errors += sample.value;
        }
    }
    let mut routes: Vec<Route> = buckets
        .into_iter()
        .map(|((method, template), counts)| {
            let counts: Vec<(f64, f64)> = counts
                .into_iter()
                .map(|(le, count)| (f64::from_bits(le), count))
                .collect();
            Route {
                method,
                template,
                calls: counts.last().map_or(0.0, |&(_, count)| count),
                p50: quantile(0.5, &counts),
                p95: quantile(0.95, &counts),
            }
        })
        .collect();
    let requests = routes.iter().map(|route| route.calls).sum();
    let slow = |route: &Route| route.p95.map_or(0.0, |p95| p95.seconds);
    let past = |route: &Route| route.p95.is_some_and(|p95| p95.over);
    routes.sort_by(|a, b| {
        slow(b)
            .total_cmp(&slow(a))
            .then_with(|| past(b).cmp(&past(a)))
    });
    routes.truncate(SHOWN_ROUTES);
    Traffic {
        requests,
        errors,
        routes,
    }
}

/// The `q` quantile of cumulative `buckets` (bound, count), sorted by bound
/// and ending at `+Inf`, by linear interpolation within the bucket that holds
/// it, as Prometheus's `histogram_quantile` reads one. Of a quantile in the
/// `+Inf` bucket only the highest finite bound is known.
fn quantile(q: f64, buckets: &[(f64, f64)]) -> Option<Quantile> {
    let read = |seconds| {
        Some(Quantile {
            seconds,
            over: false,
        })
    };
    let total = buckets.last().map(|&(_, count)| count)?;
    if total <= 0.0 {
        return None;
    }
    let rank = q * total;
    let mut lower = (0.0, 0.0);
    for &(upper, count) in buckets {
        if count >= rank {
            if upper.is_infinite() {
                return Some(Quantile {
                    seconds: lower.0,
                    over: true,
                });
            }
            let within = count - lower.1;
            if within <= 0.0 {
                return read(upper);
            }
            return read(lower.0 + (upper - lower.0) * (rank - lower.1) / within);
        }
        lower = (upper, count);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bucket(method: &str, route: &str, status: &str, le: &str, value: f64) -> Measurement {
        Measurement {
            labels: BTreeMap::from([
                ("http_request_method".to_owned(), method.to_owned()),
                ("http_route".to_owned(), route.to_owned()),
                ("http_response_status_code".to_owned(), status.to_owned()),
                ("le".to_owned(), le.to_owned()),
            ]),
            value,
        }
    }

    #[test]
    fn the_buckets_give_calls_errors_and_quantiles() {
        let samples = vec![
            bucket("GET", "/ehr", "200", "0.1", 50.0),
            bucket("GET", "/ehr", "200", "1", 90.0),
            bucket("GET", "/ehr", "200", "+Inf", 100.0),
            bucket("GET", "/ehr", "503", "0.1", 0.0),
            bucket("GET", "/ehr", "503", "1", 0.0),
            bucket("GET", "/ehr", "503", "+Inf", 4.0),
            Measurement {
                labels: BTreeMap::from([("http_route".to_owned(), "/ehr".to_owned())]),
                value: 12.5,
            },
        ];
        let traffic = traffic(&samples);
        assert!((traffic.requests - 104.0).abs() < 1e-9);
        assert!((traffic.errors - 4.0).abs() < 1e-9);
        let route = traffic.routes.first().expect("one route");
        assert!((route.calls - 104.0).abs() < 1e-9);
        let median = route.p50.expect("a median");
        assert!((median.seconds - (0.1 + 0.9 * 2.0 / 40.0)).abs() < 1e-9);
        assert!(!median.over, "{median:?}");
        let p95 = route.p95.expect("a p95");
        assert!((p95.seconds - 1.0).abs() < 1e-9, "{p95:?}");
        assert!(p95.over, "it lies past the last finite bound: {p95:?}");
    }

    #[test]
    fn a_histogram_with_no_requests_has_no_quantile() {
        assert_eq!(quantile(0.5, &[(0.1, 0.0), (f64::INFINITY, 0.0)]), None);
    }

    #[test]
    fn the_exporters_own_labels_are_left_out() {
        let labels = BTreeMap::from([
            ("otel_scope_name".to_owned(), "ferroehr".to_owned()),
            ("state".to_owned(), "idle".to_owned()),
        ]);
        assert_eq!(shown(&labels), "state=idle");
    }
}
