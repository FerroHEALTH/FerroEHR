// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A template example and a stored query's read and lists confirm their
//! policy copies after they ran (#6837): their own statement reads the policy
//! and definition revisions beside its rows, and a run decided on a copy
//! behind them is dropped and run once more behind the up-front confirm. On a
//! replica that hears no notification, a policy change made through another
//! replica therefore runs each of them once more, and the next runs once. No
//! openEHR spec governs the copies: our own design.

use http::StatusCode;
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData, ScopeMetrics, SumDataPoint};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use serde_json::{Value, json};

use crate::common::{self, BASE, EXT};
use crate::hospital::build::{directive, world};
use crate::hospital::replicas::deaf;
use crate::hospital::world::{
    LAB_TEMPLATE, ROLES, ROOT, World, call, call_matching, coded_in, credential, served,
};

/// A meter provider whose access-path instruments land in `exporter`.
fn instruments() -> (SdkMeterProvider, InMemoryMetricExporter) {
    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .build();
    ferroehr::telemetry::access_path::init(&provider.meter("ferroehr"));
    (provider, exporter)
}

/// The reads run again (`access_policy_reruns_total`), every operation summed.
fn reruns(provider: &SdkMeterProvider, exporter: &InMemoryMetricExporter) -> u64 {
    provider.force_flush().expect("flush the instruments");
    let finished = exporter.get_finished_metrics().expect("finished metrics");
    finished.last().map_or(0, |last| {
        last.scope_metrics()
            .flat_map(ScopeMetrics::metrics)
            .filter(|metric| {
                metric.name() == ferroehr::telemetry::access_path::ACCESS_POLICY_RERUNS
            })
            .map(|metric| match metric.data() {
                AggregatedMetrics::U64(MetricData::Sum(sum)) => {
                    sum.data_points().map(SumDataPoint::value).sum::<u64>()
                }
                _ => 0,
            })
            .sum()
    })
}

/// The stored query the reads address.
const STORED: &str = "org.sint-example::compositions";

/// Stores [`STORED`] at version 1.0.0 through the world's own replica.
async fn store_query(world: &World) {
    let (status, _, body) = served(
        &world.app,
        common::req("PUT", format!("{BASE}/definition/query/{STORED}/1.0.0"))
            .auth(credential(ROOT))
            .header(http::header::CONTENT_TYPE, "text/plain")
            .body("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c".to_owned())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the stored query: {body}");
}

/// The controller's policy changed through the world's replica, one more
/// deny for every cardiologist ahead of every other rule; the new policy
/// version. A professional's definition read names no EHR, so no rule of the
/// policy decides it.
async fn deny_the_cardiologists(world: &World) -> String {
    let uri = format!("{EXT}/admin/access_policy");
    let current = call(&world.app, ROOT, "GET", &uri, None, None).await;
    assert_eq!(
        current.status,
        StatusCode::OK,
        "the policy: {}",
        current.body
    );
    let mut policy: Value = current.json();
    let deny = directive(
        "controller_rule",
        "deny",
        &json!({ "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE",
            "role": coded_in(ROLES, "cardiologist") }] }),
    );
    policy["rules"]
        .as_array_mut()
        .expect("the policy has rules")
        .insert(0, deny);
    let changed = call_matching(&world.app, ROOT, ("PUT", &uri), &world.policy, &policy).await;
    assert_eq!(
        changed.status,
        StatusCode::OK,
        "the change: {}",
        changed.body
    );
    changed.etag()
}

/// A policy change the replica never heard of is found by each definition
/// read's own statement: the run decided on the old copy is dropped and runs
/// once more on the confirmed copy, and the next read runs once.
#[tokio::test]
async fn a_definition_read_on_a_policy_copy_behind_the_store_runs_once_more() {
    let (provider, exporter) = instruments();
    let mut world = Box::pin(world()).await;
    store_query(&world).await;
    let (other, _drain, _elsewhere) = deaf(&world).await;
    let template = urlencoding::encode(LAB_TEMPLATE);
    let reads = [
        format!("{BASE}/definition/template/adl1.4/{template}/example"),
        format!("{BASE}/definition/query/{STORED}/1.0.0"),
        format!("{BASE}/definition/query/{STORED}"),
        format!("{BASE}/definition/query"),
    ];
    for uri in &reads {
        let read = call(&other, "jansen", "GET", uri, Some("TREAT"), None).await;
        assert_eq!(read.status, StatusCode::OK, "{uri} before: {}", read.body);
    }
    let before = reruns(&provider, &exporter);
    for uri in &reads {
        let read = call(&other, "jansen", "GET", uri, Some("TREAT"), None).await;
        assert_eq!(read.status, StatusCode::OK, "{uri} again: {}", read.body);
    }
    assert_eq!(
        reruns(&provider, &exporter),
        before,
        "copies in force run once"
    );

    for (count, uri) in (1..).zip(&reads) {
        world.policy = deny_the_cardiologists(&world).await;
        let read = call(&other, "jansen", "GET", uri, Some("TREAT"), None).await;
        assert_eq!(
            read.status,
            StatusCode::OK,
            "{uri} on the stale copy: {}",
            read.body
        );
        assert_eq!(
            reruns(&provider, &exporter),
            before + count,
            "{uri} found its copy behind and ran once more, and only once"
        );
        let read = call(&other, "jansen", "GET", uri, Some("TREAT"), None).await;
        assert_eq!(
            read.status,
            StatusCode::OK,
            "{uri} confirmed: {}",
            read.body
        );
        assert_eq!(
            reruns(&provider, &exporter),
            before + count,
            "{uri}: the confirmed copy decides the next read at once"
        );
    }
}
