// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A COMPOSITION read in canonical JSON in both content codings (#7701): a
//! client that accepts gzip takes the gzip member the body is stored as,
//! under `Content-Encoding: gzip` (RFC 9110 §8.4.1), and a client that does
//! not takes the text it inflates to, kept in the version copy after the
//! first read. Both decode to the same bytes, carry the same weak `ETag`
//! (RFC 9110 §8.8.1, ITS-REST overview §"`ETag` and Last-Modified") and
//! answer `If-None-Match` alike (RFC 9110 §13.1.2). Keeping the text is our
//! own design.

use axum::Router;
use axum::body::Body;
use http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt as _;
use sqlx::PgPool;
use tower::ServiceExt as _;

use crate::access_evaluator_http::{app, credential, ehr_with_composition};
use crate::common::BASE;
use crate::rendered_read_http::renderings;

/// The nurse's JSON read of `uri` with the extra request headers `extra`:
/// its status, headers and body as sent.
async fn read(
    app: &Router,
    uri: &str,
    extra: &[(header::HeaderName, &str)],
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut request = Request::get(uri)
        .header(header::AUTHORIZATION, credential("nurse"))
        .header(header::ACCEPT, "application/json");
    for (name, value) in extra {
        request = request.header(name, *value);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).expect("a request"))
        .await
        .expect("a response");
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("the body")
        .to_bytes()
        .to_vec();
    (status, headers, body)
}

/// The gzip member the first version of `vo` is stored as.
async fn stored_member(pool: &PgPool, vo: &str) -> Vec<u8> {
    sqlx::query_scalar(
        "SELECT body FROM clinical.version WHERE vo_id = $1::uuid AND sys_version = 1",
    )
    .bind(vo)
    .fetch_one(pool)
    .await
    .expect("the stored body reads")
}

fn inflate(member: &[u8]) -> Vec<u8> {
    ferroehr::storage::gzip::inflate(member).expect("a gzip member")
}

fn named<'h>(headers: &'h HeaderMap, name: &header::HeaderName) -> Option<&'h str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

const GZIP: (header::HeaderName, &str) = (header::ACCEPT_ENCODING, "gzip");

#[tokio::test]
async fn both_codings_serve_the_same_text_under_the_same_weak_etag() {
    let (_db, pool, service, app) = app().await;
    let (ehr, vo) = ehr_with_composition(&app).await;
    let latest = format!("{BASE}/ehr/{ehr}/composition/{vo}");
    let member = stored_member(&pool, &vo).await;

    let (status, coded, sent) = read(&app, &latest, &[GZIP]).await;
    assert_eq!(status, StatusCode::OK, "the gzip read");
    assert_eq!(named(&coded, &header::CONTENT_ENCODING), Some("gzip"));
    assert_eq!(named(&coded, &header::VARY), Some("accept-encoding"));
    assert!(sent == member, "the stored member goes out as stored");
    service.upkeep().await;
    assert_eq!(renderings(&service), 0, "a gzip read keeps no text");

    let text = inflate(&member);
    for round in ["first", "kept"] {
        let (status, plain, sent) = read(&app, &latest, &[]).await;
        assert_eq!(status, StatusCode::OK, "the {round} identity read");
        assert!(plain.get(header::CONTENT_ENCODING).is_none(), "{round}");
        assert!(
            sent == text,
            "the {round} identity read is the inflated member"
        );
        assert_eq!(
            plain.get(header::ETAG),
            coded.get(header::ETAG),
            "one weak ETag for both codings"
        );
        service.upkeep().await;
        assert_eq!(renderings(&service), 1, "the {round} read keeps one text");
    }
    let refused = (header::ACCEPT_ENCODING, "gzip;q=0, identity");
    let (_, plain, sent) = read(&app, &latest, &[refused]).await;
    assert!(plain.get(header::CONTENT_ENCODING).is_none());
    assert!(sent == text, "a refused gzip is served the text");

    let stored: serde_json::Value = serde_json::from_slice(&text).expect("the JSON body");
    let uid = stored["uid"]["value"].as_str().expect("the version uid");
    let version = format!("{BASE}/ehr/{ehr}/composition/{uid}");
    let etag = named(&coded, &header::ETAG).expect("an ETag").to_owned();
    assert_eq!(etag, format!("W/\"{uid}\""), "the weak version uid");
    for coding in [Some(GZIP), None] {
        let mut extra = vec![(header::IF_NONE_MATCH, etag.as_str())];
        extra.extend(coding.clone());
        let (status, headers, sent) = read(&app, &version, &extra).await;
        assert_eq!(status, StatusCode::NOT_MODIFIED, "{coding:?}");
        assert!(sent.is_empty(), "a 304 has no body");
        assert_eq!(named(&headers, &header::ETAG), Some(etag.as_str()));
        assert_eq!(
            named(&headers, &header::VARY),
            Some("accept-encoding"),
            "a 304 names the field its 200 varies by (RFC 9110 §15.4.5)"
        );
        extra[0] = (header::IF_NONE_MATCH, "W/\"another::version::1\"");
        let (status, headers, sent) = read(&app, &version, &extra).await;
        assert_eq!(status, StatusCode::OK, "{coding:?}: another tag");
        let decoded = match named(&headers, &header::CONTENT_ENCODING) {
            Some("gzip") => inflate(&sent),
            _ => sent,
        };
        assert!(decoded == text, "{coding:?}: the same text after decoding");
    }
}

#[tokio::test]
async fn a_body_erased_between_reads_is_never_served_from_the_kept_text() {
    let (_db, pool, service, app) = app().await;
    let (ehr, vo) = ehr_with_composition(&app).await;
    let latest = format!("{BASE}/ehr/{ehr}/composition/{vo}");
    let (_, _, before) = read(&app, &latest, &[]).await;
    let (_, _, again) = read(&app, &latest, &[]).await;
    assert!(again == before, "the kept text");
    service.upkeep().await;
    assert_eq!(renderings(&service), 1);

    let mut document: serde_json::Value = serde_json::from_slice(&before).expect("the JSON body");
    document["name"]["value"] = "Erased in part".into();
    let erased = serde_json::to_string(&document).expect("the body serializes");
    let mut conn = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("a connection");
    sqlx::query("SET search_path TO clinical, public")
        .execute(&mut *conn)
        .await
        .expect("the clinical schema");
    ferroehr::storage::erasure::replace_version_body(
        &mut conn,
        ferroehr::ids::VoId(vo.parse().expect("a uuid object id")),
        1,
        &erased,
        &[0x5a; 32],
    )
    .await
    .expect("the erasure rewrites the body");
    sqlx::query("RESET search_path")
        .execute(&mut *conn)
        .await
        .expect("the pool's own schema again");
    drop(conn);

    let (status, _, after) = read(&app, &latest, &[]).await;
    assert_eq!(status, StatusCode::OK, "the read after the erasure");
    assert!(
        after == erased.as_bytes(),
        "the rewritten body, not the kept text"
    );
    let (status, coded, sent) = read(&app, &latest, &[GZIP]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(named(&coded, &header::CONTENT_ENCODING), Some("gzip"));
    assert!(inflate(&sent) == erased.as_bytes(), "the rewritten member");
    let (_, _, kept) = read(&app, &latest, &[]).await;
    assert!(
        kept == erased.as_bytes(),
        "the text kept from the rewritten body"
    );
}
