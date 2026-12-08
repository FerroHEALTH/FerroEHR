// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access-path metrics the confirm-after tests read (#7241): a meter
//! provider whose instruments land in memory, and the counters summed from
//! its last export. No openEHR spec governs the metrics: our own design.

use opentelemetry::metrics::MeterProvider as _;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData, ScopeMetrics, SumDataPoint};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};

/// A meter provider whose access-path and request instruments land in
/// `exporter`.
pub(crate) fn instruments() -> (SdkMeterProvider, InMemoryMetricExporter) {
    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .build();
    ferroehr::telemetry::access_path::init(&provider.meter("ferroehr"));
    ferroehr::telemetry::metrics::init(&provider.meter("ferroehr"));
    (provider, exporter)
}

/// The points of the counter `name` whose attributes hold `attribute`, or
/// every point when it is `None`, summed.
pub(crate) fn counted(
    provider: &SdkMeterProvider,
    exporter: &InMemoryMetricExporter,
    name: &str,
    attribute: Option<(&str, &str)>,
) -> u64 {
    provider.force_flush().expect("flush the instruments");
    let finished = exporter.get_finished_metrics().expect("finished metrics");
    let Some(last) = finished.last() else {
        return 0;
    };
    last.scope_metrics()
        .flat_map(ScopeMetrics::metrics)
        .filter(|metric| metric.name() == name)
        .map(|metric| match metric.data() {
            AggregatedMetrics::U64(MetricData::Sum(sum)) => sum
                .data_points()
                .filter(|point| {
                    attribute.is_none_or(|(key, value)| {
                        point
                            .attributes()
                            .any(|kv| kv.key.as_str() == key && kv.value.as_str() == value)
                    })
                })
                .map(SumDataPoint::value)
                .sum::<u64>(),
            _ => 0,
        })
        .sum()
}

/// The requests run again (`access_policy_reruns_total`), every operation
/// summed.
pub(crate) fn reruns(provider: &SdkMeterProvider, exporter: &InMemoryMetricExporter) -> u64 {
    counted(
        provider,
        exporter,
        ferroehr::telemetry::access_path::ACCESS_POLICY_RERUNS,
        None,
    )
}
