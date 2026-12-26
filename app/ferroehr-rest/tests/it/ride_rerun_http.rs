// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A ride's rerun is routed through the API routes again (#7680): for each
//! kind of request that rides, a bodiless read, an AQL execution and a
//! clinical commit, the request a party store change overtook runs again,
//! answers as the same request answers on its first run, and leaves the same
//! access records, the overtaken ride's none. No openEHR spec governs the
//! ride: our own design.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferroehr::config::authz::AuthzConfig;
use ferroehr::system_log::sender::{AuditHandle, start};
use ferroehr_rest::extensions::access::authz::AuthzHandle;
use ferroehr_rest::extensions::management::Observability;
use http::{HeaderMap, Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{self, BASE};

/// A grant change no replica is notified of (#6973), which overtakes the
/// next ride.
const GRANT_STAMP: &str = "INSERT INTO party.binding_grant_stamp (party_id, stamped_xid) \
                     VALUES (gen_random_uuid(), pg_current_xact_id())";

/// A caller facts change no replica is notified of (#6074), which overtakes
/// the next ride too.
const FACTS_STAMP: &str = "INSERT INTO party.binding_caller_fact_party (party_id, stamped_xid) \
                           VALUES (gen_random_uuid(), pg_current_xact_id())";

/// A server with the audit trail on, RBAC on and the Basic administrator
/// `root`, with the IPS template and one EHR; the EHR's id.
async fn app() -> (testkit::TestDb, PgPool, Router, String) {
    let (db, pool) = common::migrated_pool().await;
    let (sender, _handle): (_, AuditHandle) = start(common::local_audit(), None, pool.clone())
        .await
        .expect("the audit sender");
    let svc = common::binding_service(&pool).with_audit(sender);
    let mut config = common::api_config(false);
    common::with_basic_users(&mut config, &svc, &pool, &[("root", &["ADMIN"])]).await;
    let mut authz = AuthzConfig::default();
    authz.rbac.enabled = true;
    let authz = AuthzHandle::build(&authz, &config.api.base_path).map(Arc::new);
    let app = common::build_full(config, Arc::new(svc), authz, Observability::default()).await;
    let (status, _, body) = send(
        &app,
        as_root(
            Request::post(format!("{BASE}/definition/template/adl1.4"))
                .header(header::CONTENT_TYPE, "application/xml")
                .body(Body::from(common::ips_opt_xml())),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    let (status, _, body) = send(
        &app,
        as_root(
            Request::post(format!("{BASE}/ehr"))
                .header("Prefer", "return=representation")
                .body(Body::empty()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    let ehr = serde_json::from_str::<Value>(&body).expect("the EHR")["ehr_id"]["value"]
        .as_str()
        .expect("an EHR id")
        .to_owned();
    (db, pool, app, ehr)
}

/// `req` sent as `root`.
fn as_root(req: Result<Request<Body>, http::Error>) -> Request<Body> {
    let mut req = req.expect("a request");
    req.headers_mut().insert(
        header::AUTHORIZATION,
        common::basic_credential("root").parse().expect("a header"),
    );
    req
}

/// `req` through `app`: its status, headers and body.
async fn send(app: &Router, req: Request<Body>) -> (StatusCode, HeaderMap, String) {
    let resp = tower::ServiceExt::oneshot(app.clone(), req)
        .await
        .expect("an answer");
    let (parts, body) = resp.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX)
        .await
        .expect("the body");
    (
        parts.status,
        parts.headers,
        String::from_utf8(bytes.to_vec()).expect("a text body"),
    )
}

/// One kind of request that rides.
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// A bodiless `GET` of the EHR.
    Read,
    /// An AQL execution.
    Aql,
    /// A COMPOSITION commit.
    Commit,
}

impl Kind {
    /// `root`'s request of this kind against `ehr`.
    fn request(self, ehr: &str) -> Request<Body> {
        let req = match self {
            Self::Read => Request::get(format!("{BASE}/ehr/{ehr}"))
                .header(header::ACCEPT, "application/json")
                .body(Body::empty()),
            Self::Aql => Request::post(format!("{BASE}/query/aql"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json")
                .body(Body::from(
                    json!({
                        "q": "SELECT e/ehr_id/value FROM EHR e WHERE e/ehr_id/value = $ehr",
                        "query_parameters": { "ehr": ehr },
                    })
                    .to_string(),
                )),
            Self::Commit => Request::post(format!("{BASE}/ehr/{ehr}/composition"))
                .header(header::CONTENT_TYPE, "application/json")
                .header("Prefer", "return=minimal")
                .body(Body::from(common::ips_canonical_composition().to_string())),
        };
        as_root(req)
    }

    /// What two answers of this kind share when they answer alike: the
    /// status, the body of a read and the rows of a query, and the headers a
    /// client reads, a commit's `Location` and `ETag` up to its new version.
    fn alike(self, (status, headers, body): &(StatusCode, HeaderMap, String)) -> Value {
        let header = |name: &str| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        match self {
            Self::Read => json!({
                "status": status.as_u16(),
                "content_type": header("content-type"),
                "etag": header("etag"),
                "body": body,
            }),
            Self::Aql => {
                let answer: Value = serde_json::from_str(body).expect("a result set");
                json!({
                    "status": status.as_u16(),
                    "content_type": header("content-type"),
                    "columns": answer["columns"],
                    "rows": answer["rows"],
                })
            }
            Self::Commit => json!({
                "status": status.as_u16(),
                "location": header("location").map(|l| l.split("::").count()),
                "etag": header("etag").map(|e| e.split("::").count()),
                "body": body,
            }),
        }
    }
}

/// The access-log entries the store holds once no more land for half a
/// second.
async fn settled_entries(pool: &PgPool) -> i64 {
    let mut seen = -1;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let now: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_entry")
            .fetch_one(pool)
            .await
            .expect("the entries");
        if now == seen {
            return now;
        }
        seen = now;
    }
}

/// The instruments the access path counts on, read back by [`reruns`].
fn instruments() -> (
    opentelemetry_sdk::metrics::SdkMeterProvider,
    opentelemetry_sdk::metrics::InMemoryMetricExporter,
) {
    use opentelemetry::metrics::MeterProvider as _;
    let exporter = opentelemetry_sdk::metrics::InMemoryMetricExporter::default();
    let provider = opentelemetry_sdk::metrics::SdkMeterProvider::builder()
        .with_reader(opentelemetry_sdk::metrics::PeriodicReader::builder(exporter.clone()).build())
        .build();
    ferroehr::telemetry::access_path::init(&provider.meter("ferroehr"));
    (provider, exporter)
}

/// The requests run again (`access_policy_reruns_total`), every operation
/// summed.
fn reruns(
    provider: &opentelemetry_sdk::metrics::SdkMeterProvider,
    exporter: &opentelemetry_sdk::metrics::InMemoryMetricExporter,
) -> u64 {
    use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData, ScopeMetrics};
    provider.force_flush().expect("flush the instruments");
    let finished = exporter.get_finished_metrics().expect("finished metrics");
    let Some(last) = finished.last() else {
        return 0;
    };
    last.scope_metrics()
        .flat_map(ScopeMetrics::metrics)
        .filter(|metric| metric.name() == ferroehr::telemetry::access_path::ACCESS_POLICY_RERUNS)
        .map(|metric| match metric.data() {
            AggregatedMetrics::U64(MetricData::Sum(sum)) => sum
                .data_points()
                .map(opentelemetry_sdk::metrics::data::SumDataPoint::value)
                .sum::<u64>(),
            _ => 0,
        })
        .sum()
}

/// The COMPOSITION versions `ehr` holds.
async fn compositions(pool: &PgPool, ehr: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM version WHERE ehr_id = $1::uuid AND kind = 'COMPOSITION'",
    )
    .bind(ehr)
    .fetch_one(pool)
    .await
    .expect("the versions count")
}

/// A request of `kind` answers alike on its first run and on the rerun a
/// party store change forced, and each leaves the same access records; a
/// commit writes one version each time.
async fn a_rerun_answers_as_a_first_run(kind: Kind, stamp: &'static str) {
    let (provider, exporter) = instruments();
    let (_db, pool, app, ehr) = Box::pin(app()).await;
    let warm = send(&app, kind.request(&ehr)).await;
    assert!(warm.0.is_success(), "{kind:?} warms: {}", warm.2);
    let before = settled_entries(&pool).await;
    let versions = compositions(&pool, &ehr).await;
    let first = send(&app, kind.request(&ehr)).await;
    let after_first = settled_entries(&pool).await;
    let reruns = reruns(&provider, &exporter);
    sqlx::query(stamp).execute(&pool).await.expect("the stamp");
    let again = send(&app, kind.request(&ehr)).await;
    let after_again = settled_entries(&pool).await;
    assert!(
        reruns(&provider, &exporter) > reruns,
        "{kind:?}: the ride the stamp overtook ran again"
    );
    assert_eq!(
        kind.alike(&again),
        kind.alike(&first),
        "{kind:?}: the rerun answers as the first run"
    );
    assert_eq!(
        after_again - after_first,
        after_first - before,
        "{kind:?}: the rerun records the access once, as the first run does"
    );
    if matches!(kind, Kind::Commit) {
        assert_eq!(
            compositions(&pool, &ehr).await,
            versions + 2,
            "each commit wrote one version"
        );
    }
}

/// A bodiless read.
#[tokio::test]
async fn a_read_rerun_answers_as_its_first_run() {
    a_rerun_answers_as_a_first_run(Kind::Read, GRANT_STAMP).await;
}

/// A bodiless read a caller facts change overtook.
#[tokio::test]
async fn a_read_rerun_after_a_facts_change_answers_as_its_first_run() {
    a_rerun_answers_as_a_first_run(Kind::Read, FACTS_STAMP).await;
}

/// An AQL execution.
#[tokio::test]
async fn an_aql_rerun_answers_as_its_first_run() {
    a_rerun_answers_as_a_first_run(Kind::Aql, GRANT_STAMP).await;
}

/// A clinical commit.
#[tokio::test]
async fn a_commit_rerun_answers_as_its_first_run() {
    a_rerun_answers_as_a_first_run(Kind::Commit, GRANT_STAMP).await;
}
