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
use ferroehr_ext::multimedia::MultimediaEngine;
use ferroehr_ext::multimedia::blob::{BlobKey, BlobStore};
use http::{HeaderMap, StatusCode};
use serde_json::Value;

use crate::access_opt_out_http::trail;
use crate::access_restriction_http::{app_changed, ehr, mark, send};
use crate::common::{self, BASE, EXT};
use crate::multimedia_named_http::{named, refusal};
use crate::multimedia_spool_http::{TEMPLATE_ID, THRESHOLD, media, opt_xml, raw, replace_media};

/// The assembled router over a store in memory, with the template of the
/// documents.
async fn app() -> (testkit::TestDb, sqlx::PgPool, Router, Arc<MultimediaEngine>) {
    let engine = Arc::new(MultimediaEngine::from_parts(
        BlobStore::in_memory("media"),
        THRESHOLD,
    ));
    let offloads = Arc::clone(&engine);
    let (db, pool, app) = Box::pin(app_changed(|svc| svc.with_multimedia(offloads))).await;
    let path = format!("{BASE}/definition/template/adl1.4");
    let template = Some(("application/xml", opt_xml()));
    let (status, said) = send(&app, "POST", &path, "root", None, template).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    (db, pool, app, engine)
}

/// The clinician's commit of the template's example with `image` for every
/// image: the status, the headers and the body.
async fn commit(app: &Router, ehr: &str, image: &Value) -> (StatusCode, HeaderMap, String) {
    let path =
        format!("{BASE}/definition/template/adl1.4/{TEMPLATE_ID}/example?detail_level=complete");
    let (status, example) = send(app, "GET", &path, "clinician", None, None).await;
    assert_eq!(status, StatusCode::OK, "{example}");
    let mut body: Value = serde_json::from_str(&example).expect("a COMPOSITION");
    assert!(replace_media(&mut body, image) > 0, "a DV_MULTIMEDIA");
    let path = format!("{BASE}/ehr/{ehr}/composition");
    let request = common::req("POST", path)
        .auth(common::basic_credential("clinician"))
        .prefer_representation()
        .json(body.to_string());
    common::send(app, request.build()).await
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
