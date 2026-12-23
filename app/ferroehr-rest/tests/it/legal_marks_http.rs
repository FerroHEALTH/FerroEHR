// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! End-to-end HTTP tests for the legal marks — the ADMIN routes that set them
//! and the wire answer of every released operation a restriction refuses.
//!
//! **No openEHR spec governs any of this** (the released Admin API is exactly
//! `admin_ehr_delete` + `admin_ehr_delete_all`, and no ITS-REST operation
//! defines restriction of processing, a research objection or a retention
//! period), so both the admin wire and the `403` the released operations answer
//! are our own design/extension. What the released text does settle is the
//! shape of the refusal: `403` is the status
//! `docs/specs/openehr/ITS-REST/specifications/docs/overview/Requests_and_responses.md`
//! and RFC 9110 §15.5.4 give a request the server understood and declines, and
//! it stays distinct from the `404` an unknown resource answers — a restricted
//! record exists, and saying otherwise would be a different (wrong) statement
//! about the patient.
//!
//! The obligation under test is GDPR Art. 18(2), which leaves storage as the
//! only processing a restriction admits (`docs/law/eu/gdpr/text.html`).

use axum::body::Body;
use http::{Request, StatusCode};

use crate::common;
use crate::common::BASE;
use crate::common::{create_ehr, send_body};

fn get(path: &str) -> Request<Body> {
    common::get(&common::full(path))
}

fn post_json(path: &str, body: &str) -> Request<Body> {
    common::post_json(&common::full(path), body)
}

fn put_json(path: &str, body: &str) -> Request<Body> {
    let mut req = common::post_json(&common::full(path), body);
    *req.method_mut() = http::Method::PUT;
    req
}

/// Every released operation a whole-EHR restriction reaches answers `403`, and
/// the same operations answer normally once it is lifted.
#[tokio::test]
async fn a_restricted_ehr_refuses_every_released_read_and_write_with_403() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let ehr_id = create_ehr(&app).await;

    // The directory has to exist before the restriction, or its refusal would
    // be indistinguishable from a 404.
    let (status, body) = send_body(
        &app,
        post_json(
            &format!("/ehr/{ehr_id}/directory"),
            r#"{"_type":"FOLDER","archetype_node_id":"openEHR-EHR-FOLDER.generic.v1", "archetype_details": { "_type": "ARCHETYPED", "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" }, "rm_version": "1.1.0" },
                "name":{"_type":"DV_TEXT","value":"root"}}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "directory create: {body}");

    let reads = [
        format!("/ehr/{ehr_id}/ehr_status"),
        format!("/ehr/{ehr_id}/versioned_ehr_status/revision_history"),
        format!("/ehr/{ehr_id}/versioned_ehr_status/version"),
        format!("/ehr/{ehr_id}/directory"),
    ];
    let mut status_body = serde_json::Value::Null;
    let mut status_uid = String::new();
    for path in &reads {
        let (status, body) = send_body(&app, get(path)).await;
        assert_eq!(status, StatusCode::OK, "before the mark, {path}: {body}");
        if path.ends_with("/ehr_status") {
            let mut value: serde_json::Value = serde_json::from_str(&body).expect("status json");
            status_uid = value["uid"]["value"]
                .as_str()
                .expect("status uid")
                .to_owned();
            value.as_object_mut().expect("status object").remove("uid");
            status_body = value;
        }
    }

    let (status, body) = send_body(
        &app,
        post_json(
            "/admin/restriction",
            &format!(r#"{{"ehr_id":"{ehr_id}","ground":"gdpr-18-1-a"}}"#),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "restrict: {body}");

    for path in &reads {
        let (status, body) = send_body(&app, get(path)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        assert!(
            body.contains("restricted"),
            "the body names the restriction rather than an authorization \
             outcome, {path}: {body}"
        );
    }

    // A write is refused with the same status, and nothing is committed. The
    // body and its precondition are the ones read back before the mark, so the
    // refusal is the restriction's and not a precondition standing in for it.
    let req = common::req("PUT", format!("{BASE}/ehr/{ehr_id}/ehr_status"))
        .header(http::header::CONTENT_TYPE, "application/json")
        .header(http::header::IF_MATCH, format!("\"{status_uid}\""))
        .body(status_body.to_string())
        .build();
    let (status, body) = send_body(&app, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a write is refused: {body}");

    // Lifting restores every one of them.
    let (status, body) = send_body(
        &app,
        post_json(
            "/admin/restriction/lift",
            &format!(r#"{{"ehr_id":"{ehr_id}"}}"#),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "lift: {body}");
    for path in &reads {
        let (status, body) = send_body(&app, get(path)).await;
        assert_eq!(status, StatusCode::OK, "after the lift, {path}: {body}");
    }
}

/// The register is readable, and a lift stamps the row rather than removing it
/// — the sequence GDPR Art. 18(3) turns on.
#[tokio::test]
async fn the_register_keeps_the_request_after_the_lift() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let ehr_id = create_ehr(&app).await;

    send_body(
        &app,
        post_json(
            "/admin/restriction",
            &format!(r#"{{"ehr_id":"{ehr_id}","ground":"gdpr-18-1-c","note":"legal claim"}}"#),
        ),
    )
    .await;
    send_body(
        &app,
        post_json(
            "/admin/restriction/lift",
            &format!(r#"{{"ehr_id":"{ehr_id}"}}"#),
        ),
    )
    .await;

    let (status, body) = send_body(&app, get(&format!("/admin/restriction?ehr_id={ehr_id}"))).await;
    assert_eq!(status, StatusCode::OK, "register: {body}");
    let value: serde_json::Value = serde_json::from_str(&body).expect("register json");
    let rows = value["restrictions"].as_array().expect("restrictions");
    assert_eq!(rows.len(), 1, "the lift did not erase the request: {body}");
    assert_eq!(rows[0]["ground"], serde_json::json!("gdpr-18-1-c"));
    assert_eq!(rows[0]["note"], serde_json::json!("legal claim"));
    assert!(!rows[0]["lifted_at"].is_null(), "the lift is stamped");
}

/// The admin routes refuse a malformed body, an unknown id and a ground outside
/// the closed list before anything is recorded.
#[tokio::test]
async fn the_mark_routes_refuse_a_bad_request_before_recording_anything() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let ehr_id = create_ehr(&app).await;

    let cases = [
        (
            "/admin/restriction",
            format!(r#"{{"ehr_id":"{ehr_id}"}}"#),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/admin/restriction",
            format!(r#"{{"ehr_id":"{ehr_id}","ground":"whatever"}}"#),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/admin/restriction",
            r#"{"ehr_id":"00000000-0000-0000-0000-000000000000","ground":"national"}"#.to_owned(),
            StatusCode::NOT_FOUND,
        ),
        (
            "/admin/research-objection",
            format!(r#"{{"ehr_id":"{ehr_id}"}}"#),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/admin/research-objection",
            format!(r#"{{"ehr_id":"{ehr_id}","objected":false,"ground":"still important"}}"#),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/admin/retention/hold",
            r#"{"vo_id":"00000000-0000-0000-0000-000000000000","held":true}"#.to_owned(),
            StatusCode::NOT_FOUND,
        ),
    ];
    for (path, body, expected) in cases {
        let (status, answer) = send_body(&app, post_json(path, &body)).await;
        assert_eq!(status, expected, "{path} with {body}: {answer}");
    }

    let (status, body) = send_body(&app, get(&format!("/admin/restriction?ehr_id={ehr_id}"))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("\"restrictions\":[]"),
        "a refused request recorded nothing: {body}"
    );
}

/// The mark routes refuse a malformed EHR or object id `400` before anything
/// is recorded.
#[tokio::test]
async fn the_mark_routes_refuse_a_malformed_id() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let ehr_id = create_ehr(&app).await;
    let bad_ehr = "invalid EHR id: not-a-uuid";
    let bad_vo = "invalid versioned object id: not-a-uuid";
    let posts = [
        (
            "/admin/restriction",
            r#"{"ehr_id":"not-a-uuid","ground":"national"}"#.to_owned(),
            bad_ehr,
        ),
        (
            "/admin/restriction",
            format!(r#"{{"ehr_id":"{ehr_id}","vo_id":"not-a-uuid","ground":"national"}}"#),
            bad_vo,
        ),
        (
            "/admin/restriction/lift",
            r#"{"ehr_id":"not-a-uuid"}"#.to_owned(),
            bad_ehr,
        ),
        (
            "/admin/research-objection",
            r#"{"ehr_id":"not-a-uuid","objected":true}"#.to_owned(),
            bad_ehr,
        ),
        (
            "/admin/retention/hold",
            r#"{"vo_id":"not-a-uuid","held":true}"#.to_owned(),
            bad_vo,
        ),
    ];
    for (path, body, message) in posts {
        let (status, answer) = send_body(&app, post_json(path, &body)).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{path} with {body}: {answer}"
        );
        assert!(answer.contains(message), "{path} with {body}: {answer}");
    }
    let (status, answer) = send_body(
        &app,
        put_json(
            "/admin/retention/anchor",
            r#"{"ehr_id":"not-a-uuid","jurisdiction":"CH"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "anchor: {answer}");
    assert!(answer.contains(bad_ehr), "anchor: {answer}");
    let (status, answer) = send_body(&app, get("/admin/restriction?ehr_id=not-a-uuid")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "register: {answer}");
    assert!(answer.contains(bad_ehr), "register: {answer}");
}

/// The retention register round-trips over the wire, and the due list carries
/// the per-object hold counts.
#[tokio::test]
async fn the_retention_register_round_trips_and_lists_what_is_due() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let ehr_id = create_ehr(&app).await;

    let (status, body) = send_body(
        &app,
        put_json(
            "/admin/retention/policy",
            r#"{"kind":"EHR","jurisdiction":"CH","period":"20 years",
                "anchor":"last_commit","source":"EPDV Art. 10 Abs. 1 lit. d"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "declare: {body}");

    let (status, body) = send_body(&app, get("/admin/retention/policy")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("EPDV Art. 10 Abs. 1 lit. d"),
        "the register carries the citation the period rests on: {body}"
    );

    // A hold with only half its pair is refused: a hold with no stated reason
    // is not a record of anything.
    let (status, body) = send_body(
        &app,
        put_json(
            "/admin/retention/anchor",
            &format!(
                r#"{{"ehr_id":"{ehr_id}","jurisdiction":"CH","hold_at":"2026-09-15T00:00:00Z"}}"#
            ),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "half a hold: {body}");

    let (status, body) = send_body(
        &app,
        put_json(
            "/admin/retention/anchor",
            &format!(
                r#"{{"ehr_id":"{ehr_id}","jurisdiction":"CH",
                    "anchored_at":"1990-01-01T00:00:00Z"}}"#
            ),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "anchor: {body}");

    let (status, body) = send_body(&app, get("/admin/retention/due?limit=10")).await;
    assert_eq!(status, StatusCode::OK, "due: {body}");
    let value: serde_json::Value = serde_json::from_str(&body).expect("due json");
    let rows = value["due"].as_array().expect("due rows");
    assert_eq!(rows.len(), 1, "the anchored EHR is due: {body}");
    assert_eq!(rows[0]["ehr_id"], serde_json::json!(ehr_id));
    assert_eq!(rows[0]["objects_held"], serde_json::json!(0));

    // Listing deleted nothing: the record still serves its content.
    let (status, body) = send_body(&app, get(&format!("/ehr/{ehr_id}/ehr_status"))).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the due EHR is a list entry, not a disposal: {body}"
    );

    let (status, body) = send_body(&app, get("/admin/retention/due?limit=nonsense")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bad limit: {body}");
}

/// The whole family answers `405` while the admin API is off, like every other
/// route under the same switch.
#[tokio::test]
async fn the_mark_routes_are_behind_the_admin_switch() {
    let (pg, app) = common::app(common::api_config(false)).await;
    drop(pg);

    for req in [
        get("/admin/restriction?ehr_id=00000000-0000-0000-0000-000000000000"),
        get("/admin/retention/policy"),
        get("/admin/retention/due"),
        get("/admin/research-objection?ehr_id=00000000-0000-0000-0000-000000000000"),
        get("/admin/retention/anchor?ehr_id=00000000-0000-0000-0000-000000000000"),
        get("/admin/retention/hold?ehr_id=00000000-0000-0000-0000-000000000000"),
        post_json(
            "/admin/restriction",
            r#"{"ehr_id":"x","ground":"national"}"#,
        ),
        post_json(
            "/admin/research-objection",
            r#"{"ehr_id":"x","objected":true}"#,
        ),
    ] {
        let (status, body) = send_body(&app, req).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{body}");
    }
}

/// A restriction at SINGLE-OBJECT grain, on the operations that address a
/// COMPOSITION: the restricted composition is refused while the rest of the
/// record stays in use, which is the case GDPR Art. 18(1)(a) describes — a
/// subject contesting the accuracy of one entry.
#[tokio::test]
async fn a_restricted_composition_is_refused_while_the_record_stays_in_use() {
    let (_pg, app) = common::app(common::api_config(true)).await;

    let req = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(http::header::CONTENT_TYPE, "application/xml")
        .body(common::ips_opt_xml())
        .build();
    let (status, body) = send_body(&app, req).await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");

    let ehr_id = create_ehr(&app).await;
    let mut commit = post_json(
        &format!("/ehr/{ehr_id}/composition"),
        &common::ips_canonical_composition().to_string(),
    );
    commit.headers_mut().insert(
        "Prefer",
        http::HeaderValue::from_static("return=representation"),
    );
    let (status, body) = send_body(&app, commit).await;
    assert_eq!(status, StatusCode::CREATED, "composition commit: {body}");
    let value: serde_json::Value = serde_json::from_str(&body).expect("composition json");
    let ovid = value["uid"]["value"].as_str().expect("uid").to_owned();
    let vo_id = ovid.split("::").next().expect("object id").to_owned();

    let reads = [
        format!("/ehr/{ehr_id}/composition/{vo_id}"),
        format!("/ehr/{ehr_id}/versioned_composition/{vo_id}/revision_history"),
        format!("/ehr/{ehr_id}/versioned_composition/{vo_id}/version"),
        format!("/ehr/{ehr_id}/versioned_composition/{vo_id}/version/{ovid}"),
    ];
    for path in &reads {
        let (status, body) = send_body(&app, get(path)).await;
        assert_eq!(status, StatusCode::OK, "before the mark, {path}: {body}");
    }

    let (status, body) = send_body(
        &app,
        post_json(
            "/admin/restriction",
            &format!(r#"{{"ehr_id":"{ehr_id}","vo_id":"{vo_id}","ground":"gdpr-18-1-a"}}"#),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "restrict: {body}");

    for path in &reads {
        let (status, body) = send_body(&app, get(path)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        assert!(body.contains("restricted"), "{path}: {body}");
    }

    // A DELETE of the restricted composition is refused too: a logical delete
    // commits a new version, which is processing Art. 18(2) does not admit.
    let req = common::req("DELETE", format!("{BASE}/ehr/{ehr_id}/composition/{ovid}")).build();
    let (status, body) = send_body(&app, req).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a delete is refused: {body}");
    // The write raises the restriction as a `ServiceError`, and it answers
    // with the restriction's own problem type, as the reads above do.
    let kind = serde_json::from_str::<serde_json::Value>(&body).expect("problem json")["type"]
        .as_str()
        .expect("a problem type")
        .to_owned();
    assert!(
        kind.ends_with("processing-restricted"),
        "a restricted write names the restriction, not an authorization outcome: {kind}"
    );

    // The rest of the record is untouched: this is the grain the whole issue
    // turns on.
    let (status, body) = send_body(&app, get(&format!("/ehr/{ehr_id}/ehr_status"))).await;
    assert_eq!(status, StatusCode::OK, "the EHR_STATUS still reads: {body}");

    send_body(
        &app,
        post_json(
            "/admin/restriction/lift",
            &format!(r#"{{"ehr_id":"{ehr_id}","vo_id":"{vo_id}"}}"#),
        ),
    )
    .await;
    let (status, body) = send_body(&app, get(&reads[0])).await;
    assert_eq!(status, StatusCode::OK, "after the lift: {body}");
}

/// The read of one mark, as JSON.
async fn mark(app: &axum::Router, path: &str) -> serde_json::Value {
    let (status, body) = send_body(app, get(path)).await;
    assert_eq!(status, StatusCode::OK, "a mark read answers: {body}");
    serde_json::from_str(&body).expect("mark json")
}

/// The research objection, the retention anchor and the held objects read
/// back as they were set, each with its empty state first (#6690).
#[tokio::test]
async fn the_objection_the_anchor_and_the_holds_read_back_as_set() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let ehr_id = create_ehr(&app).await;
    let objection = format!("/admin/research-objection?ehr_id={ehr_id}");
    let anchor = format!("/admin/retention/anchor?ehr_id={ehr_id}");
    let holds = format!("/admin/retention/hold?ehr_id={ehr_id}");

    let none = mark(&app, &objection).await;
    assert_eq!(none["objected"], serde_json::json!(false), "{none}");
    assert!(none["objected_at"].is_null(), "{none}");
    assert!(mark(&app, &anchor).await["anchor"].is_null());
    assert_eq!(mark(&app, &holds).await["holds"], serde_json::json!([]));

    let set = |path: &'static str, body: String| post_json(path, &body);
    let (status, body) = send_body(
        &app,
        set(
            "/admin/research-objection",
            format!(r#"{{"ehr_id":"{ehr_id}","objected":true}}"#),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "objection: {body}");
    let stands = mark(&app, &objection).await;
    assert_eq!(stands["objected"], serde_json::json!(true), "{stands}");
    assert!(stands["objected_at"].is_string(), "{stands}");
    assert!(stands["ground"].is_null(), "{stands}");

    let (status, body) = send_body(
        &app,
        set(
            "/admin/research-objection",
            format!(r#"{{"ehr_id":"{ehr_id}","objected":true,"ground":"public interest"}}"#),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "override: {body}");
    let overridden = mark(&app, &objection).await;
    assert_eq!(
        overridden["objected"],
        serde_json::json!(false),
        "{overridden}"
    );
    assert_eq!(overridden["ground"], serde_json::json!("public interest"));

    let (status, body) = send_body(
        &app,
        put_json(
            "/admin/retention/anchor",
            &format!(
                r#"{{"ehr_id":"{ehr_id}","jurisdiction":"CH",
                    "anchored_at":"1990-01-01T00:00:00Z",
                    "hold_at":"2026-09-15T00:00:00Z","hold_ground":"litigation"}}"#
            ),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "anchor: {body}");
    let anchored = mark(&app, &anchor).await;
    assert_eq!(anchored["anchor"]["jurisdiction"], serde_json::json!("CH"));
    assert_eq!(
        anchored["anchor"]["hold_ground"],
        serde_json::json!("litigation")
    );
    assert!(anchored["anchor"]["anchored_at"].is_string(), "{anchored}");

    let (status, body) = send_body(&app, get(&format!("/ehr/{ehr_id}/versioned_ehr_status"))).await;
    assert_eq!(status, StatusCode::OK, "versioned status: {body}");
    let status_vo: serde_json::Value = serde_json::from_str(&body).expect("versioned json");
    let vo_id = status_vo["uid"]["value"].as_str().expect("uid").to_owned();
    let (status, body) = send_body(
        &app,
        set(
            "/admin/retention/hold",
            format!(r#"{{"vo_id":"{vo_id}","held":true}}"#),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "hold: {body}");
    let held = mark(&app, &holds).await;
    assert_eq!(
        held["holds"][0]["vo_id"],
        serde_json::json!(vo_id),
        "{held}"
    );
    assert!(held["holds"][0]["held_at"].is_string(), "{held}");
}

/// Each read refuses a missing or malformed `ehr_id` with `400` and an
/// unknown EHR with `404` (#6690).
#[tokio::test]
async fn the_mark_reads_refuse_a_bad_or_unknown_ehr() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    for path in [
        "/admin/research-objection",
        "/admin/retention/anchor",
        "/admin/retention/hold",
    ] {
        let (status, body) = send_body(&app, get(path)).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{path} without ehr_id: {body}"
        );
        let (status, body) = send_body(&app, get(&format!("{path}?ehr_id=nonsense"))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path} malformed: {body}");
        let unknown = format!("{path}?ehr_id=00000000-0000-4000-8000-000000000000");
        let (status, body) = send_body(&app, get(&unknown)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path} unknown: {body}");
    }
}

/// The query a client reads one record's compositions with.
const COMPOSITIONS: &str = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
     WHERE e/ehr_id/value = $ehr_id";

/// The compositions [`COMPOSITIONS`] answers for `ehr_id`, the request naming
/// the EHR when `named` says so (ITS-REST `docs/query/Request.md`, "About the
/// `ehr_id` parameter").
async fn compositions(app: &axum::Router, ehr_id: &str, named: bool) -> usize {
    let mut asked = post_json(
        "/query/aql",
        &serde_json::json!({ "q": COMPOSITIONS, "query_parameters": { "ehr_id": ehr_id } })
            .to_string(),
    );
    if named {
        asked.headers_mut().insert(
            "openehr-ehr-id",
            http::HeaderValue::from_str(ehr_id).expect("an EHR id"),
        );
    }
    let (status, body) = send_body(app, asked).await;
    assert_eq!(status, StatusCode::OK, "the query runs: {body}");
    let set: serde_json::Value = serde_json::from_str(&body).expect("a result set");
    set["rows"].as_array().expect("rows").len()
}

/// A new EHR holding one composition; its id.
async fn ehr_with_a_composition(app: &axum::Router) -> String {
    let ehr_id = create_ehr(app).await;
    let (status, body) = send_body(
        app,
        post_json(
            &format!("/ehr/{ehr_id}/composition"),
            &common::ips_canonical_composition().to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "composition commit: {body}");
    ehr_id
}

/// What a client that draws one record can know of it, for a record that is
/// not queryable, one whose person objected to research and one whose
/// processing is restricted (#8041).
///
/// A query answers no rows and no error for a record it leaves out, so a
/// client that took no rows for an empty record would state a falsehood. The
/// read of the `EHR_STATUS` tells the two apart, and the query that names the
/// EHR reads every record that read lets through.
#[tokio::test]
async fn a_record_a_query_leaves_out_is_told_from_an_empty_one() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let req = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(http::header::CONTENT_TYPE, "application/xml")
        .body(common::ips_opt_xml())
        .build();
    let (status, body) = send_body(&app, req).await;
    assert_eq!(status, StatusCode::CREATED, "OPT upload: {body}");

    let unqueryable = ehr_with_a_composition(&app).await;
    let (_, body) = send_body(&app, get(&format!("/ehr/{unqueryable}/ehr_status"))).await;
    let mut ehr_status: serde_json::Value = serde_json::from_str(&body).expect("status json");
    let uid = ehr_status["uid"]["value"]
        .as_str()
        .expect("status uid")
        .to_owned();
    let fields = ehr_status.as_object_mut().expect("status object");
    fields.remove("uid");
    fields.insert("is_queryable".to_owned(), serde_json::Value::Bool(false));
    let mut update = put_json(
        &format!("/ehr/{unqueryable}/ehr_status"),
        &ehr_status.to_string(),
    );
    update.headers_mut().insert(
        http::header::IF_MATCH,
        http::HeaderValue::from_str(&format!("\"{uid}\"")).expect("an ETag"),
    );
    let (status, body) = send_body(&app, update).await;
    assert!(status.is_success(), "the status update: {status} {body}");

    let objecting = ehr_with_a_composition(&app).await;
    let (status, body) = send_body(
        &app,
        post_json(
            "/admin/research-objection",
            &format!(r#"{{"ehr_id":"{objecting}","objected":true}}"#),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "object: {body}");

    for (record, ehr_id) in [("not queryable", &unqueryable), ("objecting", &objecting)] {
        let (status, body) = send_body(&app, get(&format!("/ehr/{ehr_id}/ehr_status"))).await;
        assert_eq!(status, StatusCode::OK, "{record}: {body}");
        assert_eq!(
            compositions(&app, ehr_id, false).await,
            0,
            "{record}: a query that names no EHR is one over the population"
        );
        assert_eq!(
            compositions(&app, ehr_id, true).await,
            1,
            "{record}: a query that names the EHR reads it"
        );
    }

    let restricted = ehr_with_a_composition(&app).await;
    let (status, body) = send_body(
        &app,
        post_json(
            "/admin/restriction",
            &format!(r#"{{"ehr_id":"{restricted}","ground":"gdpr-18-1-a"}}"#),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "restrict: {body}");
    assert_eq!(
        compositions(&app, &restricted, true).await,
        0,
        "a restriction holds in a query that names the EHR too"
    );
    let (status, body) = send_body(&app, get(&format!("/ehr/{restricted}/ehr_status"))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the restriction: {body}");
    let problem: serde_json::Value = serde_json::from_str(&body).expect("a problem");
    assert!(
        problem["type"]
            .as_str()
            .is_some_and(|kind| kind.ends_with("processing-restricted")),
        "the refusal names the restriction: {body}"
    );
}

/// The value each path parameter of a released EHR read takes in the record
/// `ehr`, so a read the specification adds is asked too, or fails for want of
/// a value.
struct Record {
    ehr: String,
    composition: String,
    status: String,
    directory: String,
    contribution: String,
}

impl Record {
    /// The path of the released operation `op` at `template`, its parameters
    /// filled in.
    fn path(&self, op: &str, template: &str) -> String {
        let object = |version: &str| version.split("::").next().unwrap_or_default().to_owned();
        let version = if op.contains("ehr_status") {
            &self.status
        } else if op.contains("directory") {
            &self.directory
        } else {
            &self.composition
        };
        let path = template
            .replace("{ehr_id}", &self.ehr)
            .replace("{contribution_uid}", &self.contribution)
            .replace("{version_uid}", version)
            .replace("{versioned_object_uid}", &object(version))
            .replace("{uid_based_id}", &object(version));
        assert!(!path.contains('{'), "{op}: no value for {path}");
        path
    }
}

/// A record with a composition, a directory and a tag, whose subject is
/// `subject` in the namespace [`common::TEST_SUBJECTS`].
async fn record(app: &axum::Router, subject: &str) -> Record {
    let template = common::req("POST", format!("{BASE}/definition/template/adl1.4"))
        .header(http::header::CONTENT_TYPE, "application/xml")
        .body(common::ips_opt_xml())
        .build();
    let (code, body) = send_body(app, template).await;
    assert_eq!(code, StatusCode::CREATED, "the template: {body}");
    let created = post_json("/ehr", &common::subject_status(subject));
    let (code, headers, body) = common::send(app, created).await;
    assert_eq!(code, StatusCode::CREATED, "the EHR: {body}");
    let ehr = common::etag_uid(&headers);
    let folder = serde_json::json!({ "_type": "FOLDER",
        "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" } },
        "name": { "_type": "DV_TEXT", "value": "root" } });
    let request = post_json(&format!("/ehr/{ehr}/directory"), &folder.to_string());
    let (code, headers, body) = common::send(app, request).await;
    assert_eq!(code, StatusCode::CREATED, "the directory: {body}");
    let directory = common::etag_uid(&headers);
    let request = post_json(
        &format!("/ehr/{ehr}/composition"),
        &common::ips_canonical_composition().to_string(),
    );
    let (code, headers, body) = common::send(app, request).await;
    assert_eq!(code, StatusCode::CREATED, "the composition: {body}");
    let composition = common::etag_uid(&headers);
    let (code, body) = common::send_json(app, get(&format!("/ehr/{ehr}/ehr_status"))).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let status = body["uid"]["value"].as_str().expect("a uid").to_owned();
    let envelope = format!(
        "/ehr/{ehr}/versioned_composition/{}/version/{composition}",
        composition.split("::").next().unwrap_or_default()
    );
    let (code, body) = common::send_json(app, get(&envelope)).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let contribution = body["contribution"]["id"]["value"]
        .as_str()
        .expect("a contribution")
        .to_owned();
    Record {
        ehr,
        composition,
        status,
        directory,
        contribution,
    }
}

/// Every read the EHR API releases answers `403 processing-restricted` for a
/// record under a restriction of processing, the lookup by subject and
/// FerroEHR's own contribution list among them, and reads again once it is
/// lifted.
#[tokio::test]
async fn every_released_read_of_a_restricted_ehr_is_refused() {
    let (_pg, app) = common::app(common::api_config(true)).await;
    let subject = "7d6e5c4b-3a29-4817-8f06-e5d4c3b2a190";
    let record = record(&app, subject).await;
    let mut paths: Vec<String> = openehr_its::rest::generated::ehr::ROUTES
        .iter()
        .filter(|(method, _, op)| *method == "GET" && *op != "ehr_get_by_subject")
        .map(|(_, template, op)| common::full(&record.path(op, template)))
        .collect();
    assert!(paths.len() > 15, "the released reads: {paths:?}");
    paths.push(common::full(&format!(
        "/ehr?subject_id={subject}&subject_namespace={}",
        common::TEST_SUBJECTS
    )));
    paths.push(format!("{}/ehr/{}/contribution", common::EXT, record.ehr));
    let ask = async |expected: StatusCode, when: &str| {
        for path in &paths {
            let (status, body) = send_body(&app, common::get(path)).await;
            assert_eq!(status, expected, "{when}, {path}: {body}");
            if expected == StatusCode::FORBIDDEN {
                assert!(body.contains("processing-restricted"), "{path}: {body}");
            }
        }
    };
    ask(StatusCode::OK, "before the mark").await;
    let mark = format!(r#"{{"ehr_id":"{}","ground":"gdpr-18-1-a"}}"#, record.ehr);
    let (status, body) = send_body(&app, post_json("/admin/restriction", &mark)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "restrict: {body}");
    ask(StatusCode::FORBIDDEN, "under the mark").await;
    let lift = format!(r#"{{"ehr_id":"{}"}}"#, record.ehr);
    let (status, body) = send_body(&app, post_json("/admin/restriction/lift", &lift)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "lift: {body}");
    ask(StatusCode::OK, "after the lift").await;
}
