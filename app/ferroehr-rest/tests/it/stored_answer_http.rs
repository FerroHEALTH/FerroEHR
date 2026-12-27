// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a write is answered with: an `Accept` nothing serves is refused before
//! anything is stored (ITS-REST overview `Resources.md` §XML Format), and what
//! is stored is answered as stored (`Requests_and_responses.md` §HTTP status
//! codes). An incomplete version is served, given up and taken up again with
//! the content it has (RM common master06 §Version Lifecycle).

use axum::Router;
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::common::{self, BASE, create_ehr, etag_uid, req, send};

fn coded(code: &str, value: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": value,
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
            "code_string": code } })
}

fn folder(name: Option<&str>) -> Value {
    let archetype = "openEHR-EHR-FOLDER.directory.v1";
    let mut folder = json!({
        "_type": "FOLDER",
        "archetype_node_id": archetype,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0"
        }
    });
    if let Some(name) = name {
        folder["name"] = json!({ "_type": "DV_TEXT", "value": name });
    }
    folder
}

/// A CONTRIBUTION of one directory version `data` in the state `lifecycle`,
/// over the version `preceding`.
fn contribution(data: &Value, lifecycle: (&str, &str), preceding: Option<&str>) -> String {
    let change = match preceding {
        Some(_) => coded("251", "modification"),
        None => coded("249", "creation"),
    };
    let audit = json!({ "change_type": change,
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "Tester" } });
    let mut member = json!({
        "_type": "ORIGINAL_VERSION",
        "commit_audit": audit,
        "lifecycle_state": coded(lifecycle.0, lifecycle.1),
        "data": data,
    });
    if let Some(preceding) = preceding {
        member["preceding_version_uid"] =
            json!({ "_type": "OBJECT_VERSION_ID", "value": preceding });
    }
    json!({ "_type": "CONTRIBUTION", "versions": [member], "audit": audit }).to_string()
}

async fn post(
    app: &Router,
    uri: String,
    accept: &str,
    body: String,
) -> (StatusCode, HeaderMap, String) {
    let request = req("POST", uri)
        .header("accept", accept)
        .header("prefer", "return=representation")
        .json(body)
        .build();
    send(app, request).await
}

async fn read(app: &Router, uri: String, accept: &str) -> (StatusCode, HeaderMap, String) {
    send(app, req("GET", uri).header("accept", accept).build()).await
}

/// Commits one version of the directory through a CONTRIBUTION: its answer,
/// and the `version_uid` of the directory after it.
async fn commit(
    app: &Router,
    ehr: &str,
    data: &Value,
    lifecycle: (&str, &str),
    preceding: Option<&str>,
) -> (StatusCode, String, String) {
    let body = contribution(data, lifecycle, preceding);
    let uri = format!("{BASE}/ehr/{ehr}/contribution");
    let (status, _, said) = post(app, uri, "application/json", body).await;
    let (_, headers, _) = read(
        app,
        format!("{BASE}/ehr/{ehr}/directory"),
        "application/json",
    )
    .await;
    (status, said, etag_uid(&headers))
}

#[tokio::test]
async fn an_accept_nothing_serves_is_refused_before_anything_is_stored() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let set = contribution(&folder(Some("root")), ("532", "complete"), None);
    for accept in ["text/csv", "application/xml; version=3"] {
        for (path, body) in [
            ("directory", folder(Some("root")).to_string()),
            ("contribution", set.clone()),
            (
                "composition",
                common::ips_canonical_composition().to_string(),
            ),
        ] {
            let uri = format!("{BASE}/ehr/{ehr}/{path}");
            let (status, headers, said) = post(&app, uri, accept, body).await;
            assert_eq!(
                status,
                StatusCode::NOT_ACCEPTABLE,
                "{path} {accept}: {said}"
            );
            assert!(!headers.contains_key("etag"), "{path}: nothing is stored");
        }
        let (status, _, said) = read(
            &app,
            format!("{BASE}/ehr/{ehr}/directory"),
            "application/json",
        )
        .await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "no directory is stored: {said}"
        );
    }
}

#[tokio::test]
async fn a_stored_version_without_an_xml_form_is_answered_as_stored() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let uri = format!("{BASE}/ehr/{ehr}/directory");
    let body = folder(Some("a\u{b}b")).to_string();
    let (status, headers, said) = post(&app, uri.clone(), "application/xml", body).await;
    assert_eq!(status, StatusCode::CREATED, "the write is stored: {said}");
    assert_eq!(headers["preference-applied"], "return=minimal");
    assert!(headers.contains_key("location"));
    let (status, read_back, _) = read(&app, uri.clone(), "application/json").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(etag_uid(&read_back), etag_uid(&headers), "one version");
    let (status, _, _) = read(&app, uri, "application/xml").await;
    assert_eq!(status, StatusCode::NOT_ACCEPTABLE);
}

#[tokio::test]
async fn an_incomplete_version_is_served_as_json_and_not_acceptable_as_xml() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let draft = ("553", "incomplete");
    let (status, said, uid) = commit(&app, &ehr, &folder(None), draft, None).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    for uri in [
        format!("{BASE}/ehr/{ehr}/directory"),
        format!("{BASE}/ehr/{ehr}/directory/{uid}"),
    ] {
        let (status, _, _) = read(&app, uri.clone(), "application/json").await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        let (status, _, said) = read(&app, uri.clone(), "application/xml").await;
        assert_eq!(status, StatusCode::NOT_ACCEPTABLE, "{uri}: {said}");
        assert!(said.contains("application/json"), "{said}");
    }
    // One that lacks nothing the schema demands has its XML form.
    let (status, said, uid) = commit(&app, &ehr, &folder(Some("root")), draft, Some(&uid)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let uri = format!("{BASE}/ehr/{ehr}/directory/{uid}");
    let (status, _, said) = read(&app, uri, "application/xml").await;
    assert_eq!(status, StatusCode::OK, "{said}");
}

#[tokio::test]
async fn an_incomplete_version_is_abandoned_and_retrieved_with_the_content_it_has() {
    let (_pg, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let (draft, abandoned) = (("553", "incomplete"), ("801", "abandoned"));
    let (status, said, uid) = commit(&app, &ehr, &folder(None), draft, None).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let mut wrong = folder(None);
    wrong["name"] = json!(5);
    let (status, _, same) = commit(&app, &ehr, &wrong, abandoned, Some(&uid)).await;
    assert!(
        status.is_client_error(),
        "wrong content is refused: {status}"
    );
    assert_eq!(same, uid, "nothing is stored");
    let (status, said, uid) = commit(&app, &ehr, &folder(None), abandoned, Some(&uid)).await;
    assert_eq!(status, StatusCode::CREATED, "abandoned as it is: {said}");
    let (status, said, _) = commit(&app, &ehr, &folder(None), draft, Some(&uid)).await;
    assert_eq!(status, StatusCode::CREATED, "retrieved as it was: {said}");
}

/// The number of rows of `table` in the store.
async fn rows(db: &testkit::TestDb, table: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
        .fetch_one(&db.pool())
        .await
        .expect("a count")
}

/// `Accept` is judged before the store on every write that answers with a
/// body, whatever its `Prefer`, and every line of it counts (RFC 9110 §5.3).
#[tokio::test]
async fn an_accept_nothing_serves_stores_nothing_without_prefer() {
    let (db, app) = common::test_router().await;
    let template = req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header("content-type", "application/xml")
        .body(common::ips_opt_xml())
        .build();
    let (status, _, said) = send(&app, template).await;
    assert_eq!(status, StatusCode::CREATED, "the template: {said}");
    let ehr = create_ehr(&app).await;
    let person = crate::demographic_http::person_body();
    let audit = json!({ "change_type": coded("249", "creation"),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "Tester" } });
    let parties = json!({ "_type": "CONTRIBUTION", "audit": audit, "versions": [{
        "_type": "ORIGINAL_VERSION", "commit_audit": audit,
        "lifecycle_state": coded("532", "complete"), "data": person }] });
    let composition = common::ips_canonical_composition().to_string();
    let stored = (
        rows(&db, "clinical.version").await,
        rows(&db, "party.version").await,
    );
    let compositions = format!("{BASE}/ehr/{ehr}/composition");
    for (uri, body) in [
        (compositions.clone(), composition.clone()),
        (
            format!("{BASE}/demographic/contribution"),
            parties.to_string(),
        ),
    ] {
        let request = req("POST", uri.clone())
            .header("accept", "text/csv")
            .json(body)
            .build();
        let (status, _, said) = send(&app, request).await;
        assert_eq!(status, StatusCode::NOT_ACCEPTABLE, "{uri}: {said}");
    }
    let after = (
        rows(&db, "clinical.version").await,
        rows(&db, "party.version").await,
    );
    assert_eq!(after, stored, "nothing is stored");

    let request = req("POST", compositions.clone())
        .header("accept", "text/csv")
        .header("accept", "application/json")
        .json(composition)
        .build();
    let (status, headers, said) = send(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "both lines count: {said}");

    // A tag list has no XML, and the `204` of a replaced one negotiates nothing.
    let tags = format!("{compositions}/{}/tags", etag_uid(&headers));
    for (prefer, expected) in [
        ("return=representation", StatusCode::NOT_ACCEPTABLE),
        ("return=minimal", StatusCode::NO_CONTENT),
    ] {
        let request = req("PUT", tags.clone())
            .header("accept", "application/xml")
            .header("prefer", prefer)
            .json(json!([{ "key": "seen", "value": prefer }]).to_string())
            .build();
        let (status, _, said) = send(&app, request).await;
        assert_eq!(status, expected, "{prefer}: {said}");
    }
}
