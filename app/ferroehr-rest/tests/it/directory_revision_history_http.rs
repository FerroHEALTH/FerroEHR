// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The revision history of an EHR's directory
//! (`GET {extensions}/ehr/{ehr_id}/versioned_directory/revision_history`), end
//! to end over the assembled router on a real `PostgreSQL` 18.
//!
//! ITS-REST 1.1.0 serves the directory by version and at a time but no
//! `VERSIONED_FOLDER`, so the route is FerroEHR's own extension; it answers the
//! RM common `revision_history()` (`versioned_object.adoc`) in the shape of
//! `versioned_ehr_status_revision_history.yaml`. No openEHR spec governs the
//! route itself: our own design.

use std::time::Duration;

use axum::Router;
use http::{StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::common::{self, BASE, EXT, create_ehr, send};

/// A syntactically valid EHR id that is never created.
const OTHER_EHR: &str = "11111111-2222-3333-4444-555555555555";

/// The directory archetype every folder of the test carries.
const FOLDER_ARCHETYPE: &str = "openEHR-EHR-FOLDER.directory.v1";

/// A canonical directory FOLDER named `name`, with no items.
fn folder(name: &str) -> Value {
    json!({
        "_type": "FOLDER",
        "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": FOLDER_ARCHETYPE,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": FOLDER_ARCHETYPE },
            "rm_version": "1.1.0"
        }
    })
}

/// The history route of `ehr`.
fn history_uri(ehr: &str) -> String {
    format!("{EXT}/ehr/{ehr}/versioned_directory/revision_history")
}

/// The version uid an answer's weak `ETag` names.
fn etag_uid(headers: &http::HeaderMap) -> String {
    common::header(headers, header::ETAG)
        .expect("an ETag")
        .trim_start_matches("W/")
        .trim_matches('"')
        .to_owned()
}

/// Sends `method` with `folder` to the directory of `ehr`, naming `if_match`.
async fn write(
    app: &Router,
    method: &str,
    ehr: &str,
    folder: Option<&Value>,
    if_match: Option<&str>,
) -> String {
    let mut request = common::req(method, format!("{BASE}/ehr/{ehr}/directory"));
    if let Some(folder) = folder {
        request = request.json(folder.to_string());
    }
    if let Some(uid) = if_match {
        request = request.if_match(format!("\"{uid}\""));
    }
    let (status, headers, body) = send(app, request.build()).await;
    assert!(status.is_success(), "{method} directory: {status} {body}");
    etag_uid(&headers)
}

#[tokio::test]
async fn the_history_lists_each_version_of_the_directory_with_its_audit() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let first = write(&app, "POST", &ehr, Some(&folder("root")), None).await;
    let second = write(&app, "PUT", &ehr, Some(&folder("renamed")), Some(&first)).await;
    let (status, headers, body) = send(&app, common::req("GET", history_uri(&ehr)).build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let history: Value = serde_json::from_str(&body).expect("a REVISION_HISTORY");
    assert_eq!(history["_type"], "REVISION_HISTORY", "{history}");
    let items = history["items"].as_array().expect("its items");
    assert_eq!(items.len(), 2, "{history}");
    assert_eq!(
        items[0]["version_id"]["value"],
        json!(first),
        "oldest first: {history}"
    );
    assert_eq!(items[1]["version_id"]["value"], json!(second), "{history}");
    for item in items {
        assert_eq!(item["audits"][0]["_type"], "AUDIT_DETAILS", "{history}");
    }
    assert_eq!(
        items[0]["audits"][0]["change_type"]["defining_code"]["code_string"],
        "249"
    );
    assert_eq!(
        items[1]["audits"][0]["change_type"]["defining_code"]["code_string"],
        "251"
    );
    let container = first.split("::").next().expect("the object id");
    assert_eq!(etag_uid(&headers), container, "the container's ETag");
    assert!(
        common::header(&headers, header::LAST_MODIFIED).is_some(),
        "Last-Modified of the newest version"
    );
}

#[tokio::test]
async fn a_deleted_directory_keeps_its_history_with_the_deletion_last() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let first = write(&app, "POST", &ehr, Some(&folder("root")), None).await;
    let deleted = write(&app, "DELETE", &ehr, None, Some(&first)).await;
    let (status, _, body) = send(&app, common::req("GET", history_uri(&ehr)).build()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let history: Value = serde_json::from_str(&body).expect("a REVISION_HISTORY");
    let items = history["items"].as_array().expect("its items");
    assert_eq!(items.len(), 2, "{history}");
    assert_eq!(items[1]["version_id"]["value"], json!(deleted), "{history}");
    assert_eq!(
        items[1]["audits"][0]["change_type"]["defining_code"]["code_string"],
        "523"
    );
}

#[tokio::test]
async fn the_history_answers_canonical_xml_by_accept() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    write(&app, "POST", &ehr, Some(&folder("root")), None).await;
    let request = common::req("GET", history_uri(&ehr))
        .accept("application/xml")
        .build();
    let (status, _, body) = send(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("<revision_history"), "{body}");
}

#[tokio::test]
async fn an_ehr_without_a_directory_is_not_found() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let (status, _, body) = send(&app, common::req("GET", history_uri(&ehr)).build()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn an_unknown_ehr_is_not_found_and_a_malformed_id_is_refused() {
    let (_pg, app) = common::test_router().await;
    let (status, _, body) = send(&app, common::req("GET", history_uri(OTHER_EHR)).build()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, _, body) = send(&app, common::req("GET", history_uri("not-a-uuid")).build()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

/// The synthetic patient subject the audited EHR resolves to.
const SUBJECT: &str = "patient-subject-7";
/// The synthetic user the audited requests authenticate as.
const USER: &str = "registrar";

/// The access trail's rows for `operation`, polled until one has landed.
async fn trail(pool: &PgPool, operation: &str) -> Vec<(Option<String>, Option<String>)> {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let rows: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT principal, patient_id FROM audit.access_trail \
             WHERE operation = $1 ORDER BY chain_seq",
        )
        .bind(operation)
        .fetch_all(pool)
        .await
        .expect("read the trail");
        if !rows.is_empty() {
            return rows;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no record of {operation} landed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_read_of_the_history_is_recorded_against_the_ehr_and_the_user() {
    let (_db, pool, app, ehr) = common::audited_app(SUBJECT, USER).await;
    let credential = common::basic_credential(USER);
    let create = common::req("POST", format!("{BASE}/ehr/{ehr}/directory"))
        .auth(&credential)
        .json(folder("root").to_string())
        .build();
    let (status, _, body) = send(&app, create).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let read = common::req("GET", history_uri(&ehr))
        .auth(&credential)
        .build();
    let (status, _, body) = send(&app, read).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rows = trail(&pool, "versioned_directory_revision_history").await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0.as_deref(), Some(USER), "{rows:?}");
    assert_eq!(rows[0].1.as_deref(), Some(SUBJECT), "{rows:?}");
}
