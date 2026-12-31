// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Documents that name an image by the URI of this server's object store
//! (#8712), over a real PostgreSQL and a store in memory.
//!
//! RM `DV_MULTIMEDIA.uri` may refer to anything outside the record. No openEHR
//! spec governs where this server keeps an image: our own design.

use axum::Router;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroehr_ext::multimedia::blob::BlobKey;
use http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};

use crate::common::{self, BASE};
use crate::composition_notices_http::{link, listed, noticed};
use crate::multimedia_spool_http::{
    THRESHOLD, commit, composition_with, media, raw, routers, stored_media,
};

/// The key of the image [`image`] makes.
fn key() -> BlobKey {
    BlobKey::of(&raw(THRESHOLD * 2))
}

/// The image, inline.
fn image() -> Value {
    media(&STANDARD.encode(raw(THRESHOLD * 2)))
}

/// `value` naming `uri`.
fn at(mut value: Value, uri: &str) -> Value {
    value["uri"] = json!({ "_type": "DV_URI", "value": uri });
    value
}

/// The refusal of `headers` and the problem `said` without what differs for each
/// request: its time, its id in the headers and in the body, and `uri`, which it names.
pub(crate) fn refusal(headers: &HeaderMap, said: &str, uri: &str) -> (HeaderMap, Value) {
    let mut problem: Value = serde_json::from_str(&said.replace(uri, "it")).expect("a problem");
    let request = problem
        .as_object_mut()
        .and_then(|members| members.remove("instance"));
    assert!(request.is_some(), "a problem names its request: {said}");
    let mut headers = headers.clone();
    headers.remove(header::DATE);
    let id = headers.remove("x-request-id");
    assert!(id.is_some(), "an answer names its request: {headers:?}");
    (headers, problem)
}

/// The image named by `uri` and its length, without its bytes.
pub(crate) fn named(uri: &str) -> Value {
    let mut value = at(image(), uri);
    value["size"] = json!(THRESHOLD * 2);
    if let Some(members) = value.as_object_mut() {
        members.remove("data");
    }
    value
}

/// Writes a note on `uri` in the clinical domain, `seconds` old.
async fn note(db: &testkit::TestDb, uri: &str, state: &str, seconds: f64) {
    sqlx::query(
        "INSERT INTO clinical.blob_collected (uri, state, at) \
         VALUES ($1, $2, clock_timestamp() - make_interval(secs => $3))",
    )
    .bind(uri)
    .bind(state)
    .bind(seconds)
    .execute(&db.pool())
    .await
    .expect("a note");
}

async fn update(app: &Router, ehr: &str, uid: &str, body: &Value) -> (StatusCode, HeaderMap) {
    let object = uid.split("::").next().expect("an object id");
    let request = common::req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::IF_MATCH, format!("\"{uid}\""))
        .body(body.to_string())
        .build();
    let (status, headers, said) = common::send(app, request).await;
    assert!(status.is_success(), "{status} {said}");
    (status, headers)
}

#[tokio::test]
async fn a_document_that_names_an_image_nobody_holds_is_refused() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let uri = engine.store().uri_for(&key());
    let body = composition_with(&app, &named(&uri)).await.to_string();
    let (status, _, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
    assert!(said.contains("DV_MULTIMEDIA.uri"), "{said}");
    assert!(said.contains("as `data` without `uri`"), "{said}");
}

#[tokio::test]
async fn an_image_of_another_place_is_stored_as_it_is_named() {
    let (_db, app, _inline, _engine, ehr) = routers().await;
    let elsewhere = named("https://media.example.org/scan.pdf");
    let body = composition_with(&app, &elsewhere).await.to_string();
    let (status, headers, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_eq!(noticed(&headers), (None, vec![]));
}

#[tokio::test]
async fn an_expanded_document_sent_again_brings_its_image_back() {
    let (db, app, _inline, engine, ehr) = routers().await;
    let body = composition_with(&app, &image()).await.to_string();
    let (status, headers, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uid = common::etag_uid(&headers);
    let read = format!("{BASE}/ehr/{ehr}/composition/{uid}?expand_multimedia=true");
    let (status, mut expanded) = common::send_json(&app, common::req("GET", read).build()).await;
    assert_eq!(status, StatusCode::OK);
    if let Some(members) = expanded.as_object_mut() {
        members.remove("uid");
    }
    // The erasure of its last owner took the image.
    let uri = engine.store().uri_for(&key());
    engine.store().delete(&key()).await.expect("the deletion");
    note(&db, &uri, "gone", 5.0).await;

    let (status, headers, said) = commit(&app, &ehr, &expanded.to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert!(engine.store().exists(&key()).await.expect("the store"));
    let stored = stored_media(&app, &ehr, &common::etag_uid(&headers), "").await;
    assert_ne!(stored, Vec::<Value>::new());
    for value in stored {
        assert_eq!(value["uri"]["value"], json!(uri));
        assert_eq!(value.get("data"), None, "the bytes are in the object store");
    }
}

#[tokio::test]
async fn an_image_beside_the_uri_of_another_is_refused() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let another = engine.store().uri_for(&BlobKey::of(b"another"));
    let body = composition_with(&app, &at(image(), &another)).await;
    let (status, _, said) = commit(&app, &ehr, &body.to_string()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
    assert!(said.contains("DV_MULTIMEDIA.uri"), "{said}");
}

#[tokio::test]
async fn a_deletion_that_runs_says_how_long_to_wait() {
    let (db, app, _inline, engine, ehr) = routers().await;
    let uri = engine.store().uri_for(&key());
    // 400 of the 600 seconds a deletion takes at most.
    note(&db, &uri, "noted", 400.0).await;
    let body = composition_with(&app, &image()).await.to_string();
    let (status, headers, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{said}");
    let wait: u64 = headers[header::RETRY_AFTER]
        .to_str()
        .ok()
        .and_then(|text| text.parse().ok())
        .expect("seconds");
    assert!((2..=200).contains(&wait), "{wait} s of the 200 s left");

    // One that no document of the EHR holds is refused for that, whatever runs.
    let body = composition_with(&app, &named(&uri)).await.to_string();
    let (status, _, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
}

/// A document names an image where a document of the same EHR holds it; for any
/// other the answer is that for an image nobody holds.
#[tokio::test]
async fn an_image_is_named_where_a_document_of_the_ehr_holds_it() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let body = composition_with(&app, &image()).await.to_string();
    let (status, _, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uri = engine.store().uri_for(&key());
    let again = composition_with(&app, &named(&uri)).await.to_string();
    let (status, headers, said) = commit(&app, &ehr, &again).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_eq!(noticed(&headers), (None, vec![]));

    let other = common::create_ehr(&app).await;
    let nobody = engine.store().uri_for(&BlobKey::of(b"nobody holds this"));
    let absent = composition_with(&app, &named(&nobody)).await.to_string();
    let mut answers = Vec::new();
    for (body, uri) in [(again, uri), (absent, nobody)] {
        let (status, headers, said) = commit(&app, &other, &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
        answers.push(refusal(&headers, &said, &uri));
    }
    assert_eq!(answers[0], answers[1]);
}

/// A CONTRIBUTION may name in one version the image another brings.
#[tokio::test]
async fn a_contribution_names_an_image_it_brings() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let uri = engine.store().uri_for(&key());
    let coded = |code: &str, value: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": { "_type": "CODE_PHRASE", "code_string": code,
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } })
    };
    let audit = json!({ "change_type": coded("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "A committer" } });
    let mut versions = Vec::new();
    for value in [image(), named(&uri)] {
        versions.push(json!({ "lifecycle_state": coded("532", "complete"),
            "commit_audit": audit, "data": composition_with(&app, &value).await }));
    }
    let request = common::req("POST", format!("{BASE}/ehr/{ehr}/contribution"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(json!({ "audit": audit, "versions": versions }).to_string())
        .build();
    let (status, _, said) = common::send(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
}

#[tokio::test]
async fn a_correction_carries_a_lost_image_on_and_says_so() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let body = composition_with(&app, &image()).await.to_string();
    let (status, headers, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let first = common::etag_uid(&headers);
    let uri = engine.store().uri_for(&key());
    let corrected = composition_with(&app, &named(&uri)).await;

    let (_, headers) = update(&app, &ehr, &first, &corrected).await;
    assert_eq!(noticed(&headers), (None, vec![]), "the image is there");
    let second = common::etag_uid(&headers);

    engine
        .store()
        .delete(&key())
        .await
        .expect("the image is lost");
    let (_, headers) = update(&app, &ehr, &second, &corrected).await;
    let third = common::etag_uid(&headers);
    assert_eq!(
        noticed(&headers),
        (Some("image-missing=1".to_owned()), vec![link(&ehr, &third)])
    );
    assert_eq!(
        listed(&app, &ehr, &third).await,
        json!([{ "kind": "image-missing", "counted": true, "uri": uri }])
    );
}
