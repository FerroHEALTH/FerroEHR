// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A canonical JSON read of a COMPOSITION goes to a client that accepts gzip
//! as the gzip member the store holds, under `Content-Encoding: gzip` (RFC
//! 9110 §8.4.1) and `Vary: Accept-Encoding` (§12.5.5), and every other header
//! is the one the uncoded read carries. Serving the stored member is our own
//! design (#7558).

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use http::{HeaderMap, StatusCode, header};
use http_body_util::BodyExt as _;
use tower::ServiceExt as _;

use ferroehr_rest::config::AppConfig;

use crate::common::{self, BASE, etag_uid, ips_canonical_composition, ips_opt_xml, send};

/// The router under `server`, with an EHR, the IPS template and one IPS
/// composition, and the version uid of that composition.
async fn app_with(
    server: ferrohealth_server::section::ServerSection,
) -> (testkit::TestDb, Router, String, String) {
    let (db, service) = common::test_service().await;
    let mut config = AppConfig {
        server,
        ..AppConfig::default()
    };
    config.auth.shared.enabled = false;
    let app = common::router_with(config, Arc::clone(&service)).await;
    let (status, headers, body) =
        send(&app, common::req("POST", format!("{BASE}/ehr")).build()).await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    let ehr = etag_uid(&headers);
    let (status, _, body) = send(
        &app,
        common::req("POST", format!("{BASE}/definition/template/adl1.4"))
            .header(header::CONTENT_TYPE, "application/xml")
            .body(ips_opt_xml())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");
    let (status, headers, body) = send(
        &app,
        common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .json(ips_canonical_composition().to_string())
            .build(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "commit: {body}");
    let version = etag_uid(&headers);
    (db, app, ehr, version)
}

/// The read of `version` with `Accept-Encoding: coding`, when one is given,
/// as its status, headers and raw body bytes.
async fn read(
    app: &Router,
    (ehr, version): (&str, &str),
    coding: Option<&str>,
) -> (StatusCode, HeaderMap, Bytes) {
    let mut request = common::req("GET", format!("{BASE}/ehr/{ehr}/composition/{version}"))
        .accept("application/json");
    if let Some(coding) = coding {
        request = request.header(header::ACCEPT_ENCODING, coding);
    }
    let response = app
        .clone()
        .oneshot(request.build())
        .await
        .expect("a response");
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("the body")
        .to_bytes();
    (status, headers, body)
}

/// Every header of `headers` but the ones a content coding sets.
fn uncoded(headers: &HeaderMap) -> Vec<(String, String)> {
    let mut kept: Vec<(String, String)> = headers
        .iter()
        .filter(|(name, _)| {
            ![
                header::CONTENT_ENCODING,
                header::CONTENT_LENGTH,
                header::VARY,
                header::DATE,
            ]
            .contains(name)
                && name.as_str() != "x-request-id"
        })
        .map(|(name, value)| {
            (
                name.to_string(),
                value.to_str().expect("a text header").to_owned(),
            )
        })
        .collect();
    kept.sort();
    kept
}

#[tokio::test]
async fn a_gzip_client_gets_the_stored_member_and_the_same_headers() {
    let (db, app, ehr, version) = Box::pin(app_with(common::server())).await;
    let at = (ehr.as_str(), version.as_str());
    let (status, plain_headers, plain) = read(&app, at, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(plain_headers.get(header::CONTENT_ENCODING).is_none());

    let vo: uuid::Uuid = version
        .split("::")
        .next()
        .expect("a version uid")
        .parse()
        .expect("a uuid");
    let member: Vec<u8> = sqlx::query_scalar(
        "SELECT body FROM clinical.version WHERE vo_id = $1 AND sys_version = 1",
    )
    .bind(vo)
    .fetch_one(&db.pool())
    .await
    .expect("the stored member");

    for coding in ["gzip", "x-gzip", "gzip, deflate, br", "br;q=0.9, gzip"] {
        let (status, headers, coded) = read(&app, at, Some(coding)).await;
        assert_eq!(status, StatusCode::OK, "{coding}");
        assert_eq!(headers[header::CONTENT_ENCODING], "gzip", "{coding}");
        assert_eq!(headers[header::VARY], "accept-encoding", "{coding}");
        assert_eq!(
            coded.as_ref(),
            member.as_slice(),
            "{coding}: the stored member"
        );
        let inflated = ferroehr::storage::gzip::inflate(&coded).expect("it inflates");
        assert_eq!(
            inflated.as_slice(),
            plain.as_ref(),
            "{coding}: the same bytes"
        );
        assert_eq!(uncoded(&headers), uncoded(&plain_headers), "{coding}");
    }
}

#[tokio::test]
async fn another_coding_or_compression_off_serves_as_before() {
    let (_db, app, ehr, version) = Box::pin(app_with(common::server())).await;
    let at = (ehr.as_str(), version.as_str());
    let (_, _, plain) = read(&app, at, None).await;
    for coding in ["identity", "gzip;q=0", "gzip;q=0.5, br"] {
        let (status, headers, body) = read(&app, at, Some(coding)).await;
        assert_eq!(status, StatusCode::OK, "{coding}");
        assert_ne!(
            headers
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("gzip"),
            "{coding}"
        );
        if headers.get(header::CONTENT_ENCODING).is_none() {
            assert_eq!(body, plain, "{coding}");
        }
    }

    let off = ferrohealth_server::section::ServerSection {
        compression: false,
        ..common::server()
    };
    let (_db, app, ehr, version) = Box::pin(app_with(off)).await;
    let at = (ehr.as_str(), version.as_str());
    let (_, plain_headers, plain) = read(&app, at, None).await;
    let (status, headers, body) = read(&app, at, Some("gzip")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.get(header::CONTENT_ENCODING).is_none());
    assert_eq!(
        headers.get_all(header::VARY).iter().collect::<Vec<_>>(),
        plain_headers
            .get_all(header::VARY)
            .iter()
            .collect::<Vec<_>>(),
        "the read names what it varies on as the uncoded read does"
    );
    assert_eq!(body, plain);
}
