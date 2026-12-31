// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A canonical JSON COMPOSITION commit has its large `DV_MULTIMEDIA.data`
//! decoded as the body streams in (#5955): the stored reference is the one the
//! whole-body offload writes, the blob is the bytes sent, and a body the spool
//! reads differently from the decode is refused or stored exactly as a server
//! without offload refuses or stores it. No openEHR spec governs how a body is
//! read: our own design.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroehr::service::FerroEhrService;
use ferroehr_ext::multimedia::MultimediaEngine;
use ferroehr_ext::multimedia::blob::BlobStore;
use http::{StatusCode, header};
use serde_json::{Value, json};
use tracing_subscriber::layer::SubscriberExt as _;

use crate::common;
use crate::common::BASE;

/// The template whose ACTION holds an ELEMENT that admits `application/pdf`.
pub(crate) const TEMPLATE_ID: &str = "obs_act.en.v1";

/// The offload threshold of both engines.
pub(crate) const THRESHOLD: usize = 256 * 1024;

/// Two routers over one database: one whose service offloads to an in-memory
/// store, one with no multimedia engine; and an EHR.
pub(crate) async fn routers() -> (
    testkit::TestDb,
    Router,
    Router,
    Arc<MultimediaEngine>,
    String,
) {
    let (db, pool) = common::migrated_pool().await;
    let pools = ferroehr::db::domain::DomainPools::from_shared(&pool);
    let engine = Arc::new(MultimediaEngine::from_parts(
        BlobStore::in_memory("media"),
        THRESHOLD,
    ));
    let offloading = common::unauthenticated_router(Arc::new(
        FerroEhrService::new(&pools).with_multimedia(Arc::clone(&engine)),
    ))
    .await;
    let inline = common::unauthenticated_router(Arc::new(FerroEhrService::new(&pools))).await;
    for app in [&offloading, &inline] {
        let upload = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
            .header(header::CONTENT_TYPE, "application/xml")
            .body(opt_xml())
            .build();
        let (status, _headers, body) = common::send(app, upload).await;
        assert!(
            status == StatusCode::CREATED || status == StatusCode::CONFLICT,
            "OPT upload: {status} {body}"
        );
    }
    let ehr_id = common::create_ehr(&offloading).await;
    (db, offloading, inline, engine, ehr_id)
}

/// The template [`TEMPLATE_ID`].
pub(crate) fn opt_xml() -> String {
    std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/fixtures/opt/valid/minimal_all_entries.opt"),
    )
    .expect("minimal_all_entries.opt in the corpus")
}

/// `n` bytes that are not one repeated value.
pub(crate) fn raw(n: usize) -> Vec<u8> {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    (0..n)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

/// A `DV_MULTIMEDIA` with `data` inline.
pub(crate) fn media(data: &str) -> Value {
    json!({
        "_type": "DV_MULTIMEDIA",
        "media_type": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "IANA_media-types" },
            "code_string": "application/pdf"
        },
        "data": data,
        "size": 1
    })
}

/// The template's complete example with every `DV_MULTIMEDIA` replaced by
/// `media`.
pub(crate) async fn composition_with(app: &Router, media: &Value) -> Value {
    let uri =
        format!("{BASE}/definition/template/adl1.4/{TEMPLATE_ID}/example?detail_level=complete");
    let (status, mut example) = common::send_json(app, common::req("GET", uri).build()).await;
    assert_eq!(status, StatusCode::OK, "example: {example}");
    assert!(replace_media(&mut example, media) > 0, "a DV_MULTIMEDIA");
    example
}

/// Puts `media` in the place of every `DV_MULTIMEDIA` under `node`; how many.
pub(crate) fn replace_media(node: &mut Value, media: &Value) -> usize {
    match node {
        Value::Object(map) if map.get("_type").and_then(Value::as_str) == Some("DV_MULTIMEDIA") => {
            *node = media.clone();
            1
        }
        Value::Object(map) => map.values_mut().map(|v| replace_media(v, media)).sum(),
        Value::Array(items) => items.iter_mut().map(|v| replace_media(v, media)).sum(),
        _ => 0,
    }
}

fn media_of<'a>(node: &'a Value, found: &mut Vec<&'a Value>) {
    match node {
        Value::Object(map) if map.get("_type").and_then(Value::as_str) == Some("DV_MULTIMEDIA") => {
            found.push(node);
        }
        Value::Object(map) => map.values().for_each(|v| media_of(v, found)),
        Value::Array(items) => items.iter().for_each(|v| media_of(v, found)),
        _ => {}
    }
}

/// Commits `body` to `app` in frames of 4 KiB, with its `Content-Length`.
pub(crate) async fn commit(
    app: &Router,
    ehr_id: &str,
    body: &str,
) -> (StatusCode, header::HeaderMap, String) {
    let frames: Vec<Result<bytes::Bytes, std::io::Error>> = body
        .as_bytes()
        .chunks(4096)
        .map(|frame| Ok(bytes::Bytes::copy_from_slice(frame)))
        .collect();
    let req = common::req("POST", format!("{BASE}/ehr/{ehr_id}/composition"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, body.len())
        .body(axum::body::Body::from_stream(futures::stream::iter(frames)))
        .build();
    common::send(app, req).await
}

/// The `DV_MULTIMEDIA` values of the stored composition `version_uid`.
pub(crate) async fn stored_media(
    app: &Router,
    ehr_id: &str,
    version_uid: &str,
    query: &str,
) -> Vec<Value> {
    let uri = format!("{BASE}/ehr/{ehr_id}/composition/{version_uid}{query}");
    let (status, stored) = common::send_json(app, common::req("GET", uri).build()).await;
    assert_eq!(status, StatusCode::OK, "read: {stored}");
    let mut found = Vec::new();
    media_of(&stored, &mut found);
    found.into_iter().cloned().collect()
}

#[tokio::test]
async fn a_streamed_commit_stores_the_reference_the_whole_body_offload_writes() {
    let (_db, app, _inline, _engine, ehr_id) = routers().await;
    let bytes = raw(2 * 1024 * 1024 + 1);
    let text = STANDARD.encode(&bytes);
    let sent = composition_with(&app, &media(&text)).await;
    let (status, headers, body) = commit(&app, &ehr_id, &sent.to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "commit: {body}");
    let version_uid = common::etag_uid(&headers);

    // The reference: the sent values offloaded whole by an engine of the same
    // bucket and threshold.
    let reference = MultimediaEngine::from_parts(BlobStore::in_memory("media"), THRESHOLD);
    let mut expected = json!({ "media": media(&text) });
    reference
        .offload(&mut expected)
        .await
        .expect("the reference offload");
    for stored in stored_media(&app, &ehr_id, &version_uid, "").await {
        assert_eq!(stored, expected["media"], "the stored reference");
    }
    for expanded in stored_media(&app, &ehr_id, &version_uid, "?expand_multimedia=true").await {
        assert_eq!(expanded["data"], json!(text), "the blob is the bytes sent");
    }
}

#[tokio::test]
async fn a_body_the_decode_refuses_is_refused_as_without_offload() {
    let (_db, app, inline, _engine, ehr_id) = routers().await;
    let text = STANDARD.encode(raw(THRESHOLD * 4));
    let sent = composition_with(&app, &media(&text)).await.to_string();
    let bodies = [
        // A syntax error past the data, which names its column.
        format!("{} ]", sent.trim_end_matches('}')),
        // A wrong type past the data.
        sent.replacen("\"size\":1", "\"size\":\"one\"", 1),
    ];
    for (i, body) in bodies.iter().enumerate() {
        let offloaded = commit(&app, &ehr_id, body).await;
        let kept = commit(&inline, &ehr_id, body).await;
        let detail = |body: &str| {
            let problem: Value = serde_json::from_str(body).expect("a problem document");
            problem["detail"].clone()
        };
        assert_eq!(offloaded.0, kept.0, "body {i}");
        assert_eq!(detail(&offloaded.2), detail(&kept.2), "body {i}");
        assert!(offloaded.0.is_client_error(), "body {i}: {}", offloaded.0);
    }
}

#[tokio::test]
async fn data_the_spool_gives_back_or_a_uri_keeps_is_stored_as_without_offload() {
    let (_db, app, inline, _engine, ehr_id) = routers().await;
    let text = STANDARD.encode(raw(THRESHOLD * 2));
    let mut referenced = media(&text);
    referenced["uri"] = json!({ "_type": "DV_URI", "value": "https://media.example.org/a.pdf" });
    let sent = composition_with(&app, &referenced).await.to_string();
    let offloaded = commit(&app, &ehr_id, &sent).await;
    let kept = commit(&inline, &ehr_id, &sent).await;
    assert_eq!(offloaded.0, StatusCode::CREATED, "commit: {}", offloaded.2);
    assert_eq!(kept.0, StatusCode::CREATED, "commit: {}", kept.2);
    let with_offload = stored_media(&app, &ehr_id, &common::etag_uid(&offloaded.1), "").await;
    let without = stored_media(&inline, &ehr_id, &common::etag_uid(&kept.1), "").await;
    assert_eq!(with_offload, without);
    assert!(with_offload.iter().all(|m| m["data"] == json!(text)));
}

/// A party write whose stored version cannot be read back after the commit is
/// answered as stored (ITS-REST overview `Requests_and_responses.md` §HTTP
/// status codes): an offloading server reads every party write back.
#[tokio::test]
async fn a_party_write_that_cannot_be_read_back_is_answered_as_stored() {
    let (db, offloading, _inline, _engine, _ehr) = routers().await;
    let uri = format!("{BASE}/demographic/person");
    let person = crate::demographic_http::person_body().to_string();
    // The update is judged on its predecessor, so that one is stored whole.
    let request = common::req("POST", uri.clone())
        .json(person.clone())
        .build();
    let (status, headers, said) = common::send(&offloading, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let whole = common::etag_uid(&headers);
    // `jsonb` takes the number and the reader of a stored body does not.
    sqlx::raw_sql(
        "CREATE FUNCTION party.unreadable() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN NEW.body := left(NEW.body, -1) || ',\"x\":1e999}'; RETURN NEW; END $$; \
         CREATE TRIGGER unreadable BEFORE INSERT ON party.version \
         FOR EACH ROW EXECUTE FUNCTION party.unreadable()",
    )
    .execute(&db.pool())
    .await
    .expect("a trigger that stores a body no read decodes");
    let mut damaged = String::new();
    for (prefer, applied) in [
        ("return=minimal", "return=minimal"),
        ("return=representation", "return=minimal"),
        ("return=identifier", "return=identifier"),
    ] {
        let request = common::req("POST", uri.clone())
            .header("prefer", prefer)
            .json(person.clone())
            .build();
        let (status, headers, said) = common::send(&offloading, request).await;
        assert_eq!(status, StatusCode::CREATED, "{prefer}: {said}");
        assert_eq!(headers["preference-applied"], applied, "{prefer}");
        assert!(headers.contains_key(header::LOCATION), "{prefer}");
        damaged = common::etag_uid(&headers);
    }
    let update = |uid: &str| {
        let object = uid.split("::").next().expect("an object id");
        common::req("PUT", format!("{uri}/{object}"))
            .if_match(format!("\"{uid}\""))
            .prefer_representation()
            .json(person.clone())
            .build()
    };
    let (status, headers, said) = common::send(&offloading, update(&whole)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{said}");
    assert_eq!(headers["preference-applied"], "return=minimal");
    assert!(common::etag_uid(&headers).ends_with("::2"), "{headers:?}");

    // An update whose predecessor does not read is refused before its commit.
    let versions = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM party.version")
            .fetch_one(&db.pool())
            .await
            .expect("a count")
    };
    let before = versions().await;
    let (status, _, said) = common::send(&offloading, update(&damaged)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{said}");
    assert_eq!(versions().await, before, "nothing is stored");
}

/// Counts the statements that read the notes on deleted blobs (#8703).
#[derive(Clone, Default)]
struct NoteReads(Arc<AtomicU64>);

/// Whether a `sqlx::query` event names the notes in its statement or its summary.
#[derive(Default)]
struct NamesNotes(bool);

impl tracing::field::Visit for NamesNotes {
    fn record_str(&mut self, _: &tracing::field::Field, value: &str) {
        self.0 |= value.contains("blob_collected");
    }

    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for NoteReads {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() == "sqlx::query" {
            let mut seen = NamesNotes::default();
            event.record(&mut seen);
            self.0.fetch_add(u64::from(seen.0), Ordering::Relaxed);
        }
    }
}

/// A commit whose media go to the object store reads the notes on deleted blobs once
/// before each upload, however many media it has: twice, since a request that writes
/// after its version's statement runs twice. One that keeps them inline reads none.
#[tokio::test]
async fn a_commit_reads_the_notes_on_deleted_blobs_once_for_each_upload() {
    let reads = NoteReads::default();
    let _counting =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(reads.clone()));
    let (_db, app, inline, _engine, ehr_id) = routers().await;
    let text = STANDARD.encode(raw(THRESHOLD * 2));
    let sent = composition_with(&app, &media(&text)).await.to_string();
    let mut counts = Vec::new();
    for router in [&app, &inline] {
        let before = reads.0.load(Ordering::Relaxed);
        let (status, _, body) = commit(router, &ehr_id, &sent).await;
        assert_eq!(status, StatusCode::CREATED, "commit: {body}");
        counts.push(reads.0.load(Ordering::Relaxed) - before);
    }
    assert_eq!(counts, [2, 0], "offloaded, inline");
}
