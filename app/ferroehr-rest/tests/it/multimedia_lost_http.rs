// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Documents one of whose images the object store has lost (#8826), over a real
//! PostgreSQL and a store in memory.
//!
//! RM `DV_MULTIMEDIA` with a `uri` and no `data` is whole (`Not_empty`). No openEHR
//! spec governs `expand_multimedia` or where this server keeps an image: our own
//! design.

use axum::Router;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroehr_ext::multimedia::blob::BlobKey;
use http::{StatusCode, header};
use serde_json::{Value, json};

use crate::common::{self, BASE};
use crate::composition_notices_http::noticed;
use crate::multimedia_named_http::named;
use crate::multimedia_spool_http::{THRESHOLD, commit, composition_with, media, raw, routers};

/// The bytes of the image the store keeps, and of the one it loses.
fn kept() -> Vec<u8> {
    raw(THRESHOLD * 2)
}

fn lost() -> Vec<u8> {
    raw(THRESHOLD * 2 + 1)
}

fn inline(bytes: &[u8]) -> Value {
    media(&STANDARD.encode(bytes))
}

/// `document` whose feeder holds the image to lose as the original of its content
/// (RM common, `FEEDER_AUDIT.original_content`).
fn losing(mut document: Value) -> Value {
    document["feeder_audit"] = json!({ "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "feeder" },
        "original_content": inline(&lost()) });
    document
}

/// A root of `rm_type` with the image to keep in its `member`, a structure.
fn root(rm_type: &str, member: &str) -> Value {
    let archetype = format!("openEHR-EHR-{rm_type}.generic.v1");
    let mut document = json!({ "_type": rm_type,
        "name": { "_type": "DV_TEXT", "value": "generic" },
        "archetype_node_id": archetype,
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.2.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype } } });
    document[member] = json!({ "_type": "ITEM_TREE",
        "name": { "_type": "DV_TEXT", "value": "tree" }, "archetype_node_id": "at0001",
        "items": [{ "_type": "ELEMENT", "name": { "_type": "DV_TEXT", "value": "media" },
            "archetype_node_id": "at0002", "value": inline(&kept()) }] });
    losing(document)
}

/// Creates `body` at `path`; the version uid it was stored as.
async fn created(app: &Router, path: &str, body: &Value) -> String {
    let request = common::req("POST", format!("{BASE}/ehr{path}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.to_string())
        .build();
    let (status, headers, said) = common::send(app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    common::etag_uid(&headers)
}

/// The first `DV_MULTIMEDIA` under `node` that names `uri`.
fn naming<'a>(node: &'a Value, uri: &str) -> Option<&'a Value> {
    if node["_type"] == "DV_MULTIMEDIA" && node["uri"]["value"] == uri {
        return Some(node);
    }
    match node {
        Value::Object(map) => map.values().find_map(|v| naming(v, uri)),
        Value::Array(items) => items.iter().find_map(|v| naming(v, uri)),
        _ => None,
    }
}

#[tokio::test]
async fn an_expanded_read_gives_each_image_that_is_there_and_counts_the_lost_one() {
    let (_db, app, _inline, engine, _ehr) = routers().await;
    let mut status_body = root("EHR_STATUS", "other_details");
    status_body["subject"] = json!({ "_type": "PARTY_SELF" });
    status_body["is_queryable"] = json!(true);
    status_body["is_modifiable"] = json!(true);
    let ehr = created(&app, "", &status_body).await;
    let folder = created(
        &app,
        &format!("/{ehr}/directory"),
        &root("FOLDER", "details"),
    )
    .await;
    let document = losing(composition_with(&app, &inline(&kept())).await);
    let (status, headers, said) = commit(&app, &ehr, &document.to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uid = common::etag_uid(&headers);
    let object = uid.split("::").next().expect("an object id");
    let read = common::req("GET", format!("{BASE}/ehr/{ehr}/ehr_status")).build();
    let (_, headers, _) = common::send(&app, read).await;
    let status_uid = common::etag_uid(&headers);

    let store = engine.store();
    let [held, gone] = [kept(), lost()].map(|bytes| BlobKey::of(&bytes));
    store.delete(&gone).await.expect("the image is lost");
    for path in [
        format!("composition/{uid}"),
        format!("composition/{object}"),
        format!("versioned_composition/{object}/version"),
        format!("versioned_composition/{object}/version/{uid}"),
        "ehr_status".to_owned(),
        format!("ehr_status/{status_uid}"),
        "versioned_ehr_status/version".to_owned(),
        format!("versioned_ehr_status/version/{status_uid}"),
        "directory".to_owned(),
        format!("directory/{folder}"),
    ] {
        let read = format!("{BASE}/ehr/{ehr}/{path}");
        let expanded = common::req("GET", format!("{read}?expand_multimedia=true")).build();
        let (status, headers, said) = common::send(&app, expanded).await;
        assert_eq!(status, StatusCode::OK, "{path}: {said}");
        assert_eq!(
            noticed(&headers).0.as_deref(),
            Some("image-missing=1"),
            "{path}"
        );
        let body: Value = serde_json::from_str(&said).expect("a body");
        let there = naming(&body, &store.uri_for(&held)).expect("the image that is there");
        assert_eq!(there["data"], json!(STANDARD.encode(kept())), "{path}");
        let missing = naming(&body, &store.uri_for(&gone)).expect("the lost image");
        assert_eq!(missing.get("data"), None, "{path}");
        assert_eq!(missing["size"], json!(lost().len()), "{path}");

        let (status, headers, _) = common::send(&app, common::req("GET", read).build()).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(noticed(&headers).0, None, "{path}: it asks for no image");
    }
}

#[tokio::test]
async fn an_expanded_read_in_xml_counts_the_lost_image_too() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let document = losing(composition_with(&app, &inline(&kept())).await);
    let (status, headers, said) = commit(&app, &ehr, &document.to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uid = common::etag_uid(&headers);
    let gone = BlobKey::of(&lost());
    engine
        .store()
        .delete(&gone)
        .await
        .expect("the image is lost");
    let read = common::req(
        "GET",
        format!("{BASE}/ehr/{ehr}/composition/{uid}?expand_multimedia=true"),
    )
    .accept("application/xml")
    .build();
    let (status, headers, said) = common::send(&app, read).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(noticed(&headers).0.as_deref(), Some("image-missing=1"));
    assert!(said.contains(&STANDARD.encode(kept())), "the other image");
}

/// Each simplified format, a serialisation of its own, counts the lost image.
#[tokio::test]
async fn an_expanded_read_in_a_simplified_format_counts_the_lost_image_too() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let document = composition_with(&app, &inline(&lost())).await;
    let (status, headers, said) = commit(&app, &ehr, &document.to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uid = common::etag_uid(&headers);
    let gone = BlobKey::of(&lost());
    engine
        .store()
        .delete(&gone)
        .await
        .expect("the image is lost");
    for format in ["flat", "structured"] {
        let read = common::req(
            "GET",
            format!("{BASE}/ehr/{ehr}/composition/{uid}?expand_multimedia=true"),
        )
        .accept(&format!("application/openehr.wt.{format}+json"))
        .build();
        let (status, headers, said) = common::send(&app, read).await;
        assert_eq!(status, StatusCode::OK, "{format}: {said}");
        assert_eq!(
            noticed(&headers).0.as_deref(),
            Some("image-missing=1"),
            "{format}"
        );
        assert!(said.contains(&engine.store().uri_for(&gone)), "{format}");
    }
}

/// A client that revalidates the version it read with a lost image gets the image
/// once the store holds it again. RFC 9110 §15.4.5 lets a server answer `304`, and
/// a read that does not expand still does.
#[tokio::test]
async fn an_image_that_is_back_reaches_a_client_that_revalidates() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let document = losing(composition_with(&app, &inline(&kept())).await);
    let (status, headers, said) = commit(&app, &ehr, &document.to_string()).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let read = format!(
        "{BASE}/ehr/{ehr}/composition/{}",
        common::etag_uid(&headers)
    );
    let expanded = format!("{read}?expand_multimedia=true");
    let gone = BlobKey::of(&lost());
    engine
        .store()
        .delete(&gone)
        .await
        .expect("the image is lost");
    let (status, headers, said) =
        common::send(&app, common::req("GET", expanded.clone()).build()).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(noticed(&headers).0.as_deref(), Some("image-missing=1"));
    let tag = headers.get(header::ETAG).expect("an ETag").clone();

    let again = composition_with(&app, &inline(&lost())).await.to_string();
    let (status, _, said) = commit(&app, &ehr, &again).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let request = common::req("GET", expanded)
        .header(header::IF_NONE_MATCH, tag.clone())
        .build();
    let (status, headers, said) = common::send(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(noticed(&headers).0, None);
    let body: Value = serde_json::from_str(&said).expect("a body");
    let back = naming(&body, &engine.store().uri_for(&gone)).expect("the image");
    assert_eq!(back["data"], json!(STANDARD.encode(lost())));

    let request = common::req("GET", read)
        .header(header::IF_NONE_MATCH, tag)
        .build();
    let (status, _, _) = common::send(&app, request).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
}

/// `named` with `size`.
fn sized(uri: &str, size: usize) -> Value {
    let mut value = named(uri);
    value["size"] = json!(size);
    value
}

#[tokio::test]
async fn a_new_image_of_another_length_than_declared_is_refused() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let body = composition_with(&app, &inline(&kept())).await.to_string();
    let (status, _, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uri = engine.store().uri_for(&BlobKey::of(&kept()));
    let body = composition_with(&app, &sized(&uri, 77)).await.to_string();
    let (status, _, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
    assert!(said.contains("DV_MULTIMEDIA.size"), "{said}");
    assert!(said.contains("declares 77 bytes"), "{said}");
    assert!(
        said.contains(&format!("{} bytes long", kept().len())),
        "{said}"
    );
}

/// A document stored with a wrong length is read whole, and its correction is not
/// refused for what it carries on.
#[tokio::test]
async fn a_stored_image_of_another_length_than_declared_is_expanded() {
    let (_db, app, _inline, engine, ehr) = routers().await;
    let body = composition_with(&app, &inline(&kept())).await.to_string();
    let (status, headers, said) = commit(&app, &ehr, &body).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uid = common::etag_uid(&headers);
    let uri = engine.store().uri_for(&BlobKey::of(&kept()));
    let body = composition_with(&app, &sized(&uri, 77)).await.to_string();
    let object = uid.split("::").next().expect("an object id");
    let request = common::req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::IF_MATCH, format!("\"{uid}\""))
        .body(body)
        .build();
    let (status, _, said) = common::send(&app, request).await;
    assert!(status.is_success(), "{status} {said}");

    let read = format!("{BASE}/ehr/{ehr}/composition/{object}?expand_multimedia=true");
    let (status, headers, said) = common::send(&app, common::req("GET", read).build()).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(noticed(&headers).0, None);
    let body: Value = serde_json::from_str(&said).expect("a body");
    let image = naming(&body, &uri).expect("the image");
    assert_eq!(image["data"], json!(STANDARD.encode(kept())));
    assert_eq!(image["size"], json!(77), "the record stays as it is stored");
}
