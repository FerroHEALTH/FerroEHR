// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An image named by its URI in an EHR part of whose documents its subject
//! restricts (Regulation (EU) 2025/327 Art. 8), and what the access log says of
//! the images an import names.
//!
//! No openEHR spec governs where this server keeps an image: our own design.

use std::sync::Arc;

use axum::Router;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroehr::service::FerroEhrService;
use ferroehr_ext::multimedia::MultimediaEngine;
use ferroehr_ext::multimedia::blob::{BlobKey, BlobStore};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::access_opt_out_http::trail;
use crate::access_restriction_http::{
    app_changed, commit_settings, current_settings, ehr, mark, send,
};
use crate::common::{self, BASE, EXT};
use crate::multimedia_named_http::{named, refusal};
use crate::multimedia_spool_http::{TEMPLATE_ID, THRESHOLD, media, opt_xml, raw, replace_media};

/// The assembled router over a store in memory, with the template of the
/// documents.
async fn app() -> (testkit::TestDb, sqlx::PgPool, Router, Arc<MultimediaEngine>) {
    app_with(|svc| svc).await
}

/// [`app`] whose service is changed by `change` before it serves.
pub(crate) async fn app_with(
    change: impl FnOnce(FerroEhrService) -> FerroEhrService,
) -> (testkit::TestDb, sqlx::PgPool, Router, Arc<MultimediaEngine>) {
    let engine = Arc::new(MultimediaEngine::from_parts(
        BlobStore::in_memory("media"),
        THRESHOLD,
    ));
    let offloads = Arc::clone(&engine);
    let (db, pool, app) = Box::pin(app_changed(|svc| change(svc.with_multimedia(offloads)))).await;
    let path = format!("{BASE}/definition/template/adl1.4");
    let template = Some(("application/xml", opt_xml()));
    let (status, said) = send(&app, "POST", &path, "root", None, template).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    (db, pool, app, engine)
}

/// The template's example with `image` for every image.
pub(crate) async fn document(app: &Router, image: &Value) -> Value {
    let path =
        format!("{BASE}/definition/template/adl1.4/{TEMPLATE_ID}/example?detail_level=complete");
    let (status, example) = send(app, "GET", &path, "clinician", None, None).await;
    assert_eq!(status, StatusCode::OK, "{example}");
    let mut body: Value = serde_json::from_str(&example).expect("a COMPOSITION");
    assert!(replace_media(&mut body, image) > 0, "a DV_MULTIMEDIA");
    body
}

/// The clinician's commit of [`document`] with `image`: the status, the headers
/// and the body.
pub(crate) async fn commit(
    app: &Router,
    ehr: &str,
    image: &Value,
) -> (StatusCode, HeaderMap, String) {
    let body = document(app, image).await;
    let request = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .auth(common::basic_credential("clinician"))
        .prefer_representation()
        .json(body.to_string());
    common::send(app, request.build()).await
}

/// The clinician's commit of `body` over the version `preceding`.
pub(crate) async fn change(
    app: &Router,
    ehr: &str,
    preceding: &str,
    body: &Value,
) -> (StatusCode, HeaderMap, String) {
    let object = preceding.split("::").next().expect("an object id");
    let request = common::req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
        .auth(common::basic_credential("clinician"))
        .if_match(format!("\"{preceding}\""))
        .json(body.to_string());
    common::send(app, request.build()).await
}

/// `document` whose content comes from the system `origin` (RM common,
/// `FEEDER_AUDIT.originating_system_audit`).
fn from_system(mut document: Value, origin: &str) -> Value {
    document["feeder_audit"] = json!({ "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": origin } });
    document
}

/// The object id of the stored document `body`.
fn object(body: &str) -> String {
    let stored: Value = serde_json::from_str(body).expect("a COMPOSITION");
    let uid = stored["uid"]["value"].as_str().expect("a uid");
    uid.split("::").next().expect("an object id").to_owned()
}

#[tokio::test]
async fn an_image_is_named_where_its_writer_may_read_a_document_that_holds_it() {
    let (_db, _pool, app, engine) = app().await;
    let ehr = ehr(&app).await;
    let bytes = raw(THRESHOLD * 2);
    let (status, _, said) = commit(&app, &ehr, &media(&STANDARD.encode(&bytes))).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let holder = object(&said);
    let uri = engine.store().uri_for(&BlobKey::of(&bytes));
    let nobody = engine.store().uri_for(&BlobKey::of(b"nobody holds this"));

    mark(&app, &ehr, Some(&holder), false).await;
    let mut answers = Vec::new();
    for uri in [&uri, &nobody] {
        let (status, headers, said) = commit(&app, &ehr, &named(uri)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
        answers.push(refusal(&headers, &said, uri));
    }
    assert_eq!(answers[0], answers[1], "one answer for both");

    mark(&app, &ehr, Some(&holder), true).await;
    let (status, _, said) = commit(&app, &ehr, &named(&uri)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
}

#[tokio::test]
async fn an_image_is_named_where_its_writer_may_read_the_version_that_holds_it() {
    let (_db, _pool, app, engine) = app().await;
    let ehr = ehr(&app).await;
    let bytes = raw(THRESHOLD * 2);
    let uri = engine.store().uri_for(&BlobKey::of(&bytes));
    let nobody = engine.store().uri_for(&BlobKey::of(b"nobody holds this"));
    let image = media(&STANDARD.encode(&bytes));
    let first = from_system(document(&app, &image).await, "laboratory");
    let request = common::req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .auth(common::basic_credential("clinician"))
        .json(first.to_string());
    let (status, headers, said) = common::send(&app, request.build()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let first = common::etag_uid(&headers);
    let elsewhere = named("https://media.example.org/scan.pdf");
    let without = from_system(document(&app, &elsewhere).await, "ward");
    let (status, headers, said) = change(&app, &ehr, &first, &without).await;
    assert!(status.is_success(), "{status}: {said}");
    let latest = common::etag_uid(&headers);

    let (preceding, open) = current_settings(&app, &ehr).await;
    let mut withheld = common::access_directive("restriction", &[]);
    withheld["data"] = json!([{ "_type": "ACCESS_DATA_SCOPE", "origins": ["laboratory"] }]);
    let settings = common::directive_settings(&[withheld]);
    let (status, said) = commit_settings(&app, &ehr, &preceding, &settings).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    for (uid, read) in [(&first, false), (&latest, true)] {
        let path = format!("{BASE}/ehr/{ehr}/composition/{uid}");
        let (status, said) = send(&app, "GET", &path, "clinician", None, None).await;
        assert_eq!(status == StatusCode::OK, read, "{uid}: {status} {said}");
    }

    let (mut created, mut changed) = (Vec::new(), Vec::new());
    for uri in [&uri, &nobody] {
        let (status, headers, said) = commit(&app, &ehr, &named(uri)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "new: {said}");
        created.push(refusal(&headers, &said, uri));
        let body = from_system(document(&app, &named(uri)).await, "ward");
        let (status, headers, said) = change(&app, &ehr, &latest, &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "next: {said}");
        changed.push(refusal(&headers, &said, uri));
    }
    assert_eq!(created[0], created[1], "one answer for a new document");
    assert_eq!(changed[0], changed[1], "one answer for a new version");

    let (preceding, _) = current_settings(&app, &ehr).await;
    let (status, said) = commit_settings(&app, &ehr, &preceding, &open).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    let body = from_system(document(&app, &named(&uri)).await, "ward");
    let (status, _, said) = change(&app, &ehr, &latest, &body).await;
    assert!(status.is_success(), "{status}: {said}");
    let (status, _, said) = commit(&app, &ehr, &named(&uri)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
}

#[tokio::test]
async fn the_access_log_counts_the_images_an_import_names_without_their_bytes() {
    let (_source_db, _source_pool, source, engine) = app().await;
    let ehr = ehr(&source).await;
    let (status, _, said) =
        commit(&source, &ehr, &media(&STANDARD.encode(raw(THRESHOLD * 2)))).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let path = format!("{EXT}/message/export/{ehr}");
    let (status, exported) = send(&source, "GET", &path, "root", None, None).await;
    assert_eq!(status, StatusCode::OK, "{exported}");
    let uri = engine.store().uri_for(&BlobKey::of(&raw(THRESHOLD * 2)));
    assert!(exported.contains(&uri), "the export names the image");
    // The clinician is a party of the target too, and this is about the images.
    let mut exported: Value = serde_json::from_str(&exported).expect("an EXTRACT");
    let chapters = exported["chapters"].as_array_mut().expect("chapters");
    let all = chapters.len();
    chapters.retain(|chapter| chapter["name"]["value"] != "demographics");
    assert_eq!(chapters.len() + 1, all, "the parties are one chapter");

    let (_db, pool, target, _engine) = app().await;
    let path = format!("{EXT}/message/import");
    let sent = Some(("application/json", exported.to_string()));
    let (status, said) = send(&target, "POST", &path, "root", None, sent).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let record = "import-images-named:ehr-wide";
    assert_eq!(trail(&pool, record, 1).await.len(), 1);
    let counted: Option<i64> =
        sqlx::query_scalar("SELECT result_count FROM audit.access_trail WHERE resource_id = $1")
            .bind(record)
            .fetch_one(&pool)
            .await
            .expect("the record");
    assert_eq!(counted, Some(1));
}
