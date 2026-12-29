// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `EHR_ACCESS` replacement at the wire: FerroEHR's own extension
//! `PUT {extensions}/ehr/{ehr_id}/ehr_access`, shaped on the ITS-REST
//! `EHR_STATUS` update, since ITS-REST 1.1.0 publishes no `EHR_ACCESS`
//! write. It commits the one-version CONTRIBUTION the contribution route
//! would, so it meets the same writer gate. One case per answer: the write,
//! a stale or absent `If-Match`, an absent EHR, a caller who is no
//! gate-keeper, and a body that is no `EHR_ACCESS` or breaks the settings'
//! rules. The route and its refusals are our own design.

use axum::Router;
use axum::body::Body;
use ferroehr::service::DEFAULT_SYSTEM_ID;
use http::{HeaderMap, Request, StatusCode, header};
use serde_json::{Value, json};

use crate::access_evaluator_http::{app_with, credential, directive, naming, send};
use crate::common;
use crate::common::{BASE, EXT};

/// The server over the binding mapping whose administrator role is `ADMIN`,
/// so `root` is the controller and `nurse` is not.
async fn app() -> (
    testkit::TestDb,
    sqlx::PgPool,
    std::sync::Arc<ferroehr::service::FerroEhrService>,
    Router,
) {
    Box::pin(app_with(
        crate::party_binding_http::mapping().with_admin_role("ADMIN"),
    ))
    .await
}

/// A UUID no EHR or party of the store carries.
const NOBODY: &str = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f98";

/// An EHR created by the administrator, its `EHR_ACCESS` versioned object id.
async fn new_ehr(app: &Router) -> (String, String) {
    let (status, body) = send(app, "POST", &format!("{BASE}/ehr"), "root", None, None).await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    let ehr: Value = serde_json::from_str(&body).expect("EHR json");
    (
        ehr["ehr_id"]["value"].as_str().expect("ehr_id").to_owned(),
        ehr["ehr_access"]["id"]["value"]
            .as_str()
            .expect("ehr_access id")
            .to_owned(),
    )
}

/// The `EHR_ACCESS` whose settings are `settings`.
pub(crate) fn ehr_access(settings: &Value) -> Value {
    json!({
        "_type": "EHR_ACCESS",
        "archetype_node_id": "openEHR-EHR-EHR_ACCESS.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EHR_ACCESS.generic.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "EHR Access" },
        "settings": settings
    })
}

/// `user`'s `PUT` of `body` as `content_type` over the version `if_match`
/// (none when `None`), asking for `prefer`.
async fn put(
    app: &Router,
    ehr: &str,
    user: &str,
    if_match: Option<&str>,
    prefer: &str,
    (content_type, body): (&str, String),
) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::put(format!("{EXT}/ehr/{ehr}/ehr_access"))
        .header(header::AUTHORIZATION, credential(user))
        .header(header::ACCEPT, "application/json")
        .header(header::CONTENT_TYPE, content_type)
        .header("Prefer", prefer);
    if let Some(uid) = if_match {
        request = request.header(header::IF_MATCH, format!("\"{uid}\""));
    }
    common::send(app, request.body(Body::from(body)).unwrap()).await
}

/// The version `n` of the `EHR_ACCESS` whose versioned object is `vo`.
fn version(vo: &str, n: u32) -> String {
    format!("{vo}::{DEFAULT_SYSTEM_ID}::{n}")
}

/// The number of `EHR_ACCESS` versions of `ehr`.
async fn versions(app: &Router, ehr: &str) -> usize {
    let uri = format!("{EXT}/ehr/{ehr}/versioned_ehr_access/revision_history");
    let (status, body) = send(app, "GET", &uri, "root", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str::<Value>(&body).expect("JSON")["items"]
        .as_array()
        .map_or(0, Vec::len)
}

/// The newest `EHR_ACCESS` version of `ehr`, as a query answers the
/// controller.
async fn newest(app: &Router, ehr: &str) -> Value {
    crate::ehr_access_read_http::queried_versions(app, ehr, "root")
        .await
        .expect("the rows")
        .remove(0)
}

/// The controller replaces the settings: the answer names the new version in
/// its `ETag` and its `Location` under the extensions root, the read returns
/// the settings unchanged, and the version's committer is the caller the
/// server knows. `return=representation` answers the `EHR_ACCESS`.
#[tokio::test]
async fn the_controller_replaces_the_settings() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let root = common::basic_person(&pool, "root").await;
    let settings = common::access_settings("open", &[root]);
    let body = ehr_access(&settings).to_string();
    let (status, headers, answer) = put(
        &app,
        &ehr,
        "root",
        Some(&version(&vo, 1)),
        "return=minimal",
        ("application/json", body),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    let second = version(&vo, 2);
    assert_eq!(
        headers.get(header::ETAG).and_then(|v| v.to_str().ok()),
        Some(format!("W/\"{second}\"").as_str())
    );
    assert_eq!(
        headers.get(header::LOCATION).and_then(|v| v.to_str().ok()),
        Some(format!("{EXT}/ehr/{ehr}/ehr_access/{second}").as_str())
    );
    assert!(headers.contains_key(header::LAST_MODIFIED));

    let (status, body) = send(
        &app,
        "GET",
        &format!("{EXT}/ehr/{ehr}/ehr_access"),
        "root",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let read: Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(
        read["settings"], settings,
        "the settings come back unchanged"
    );

    let written = newest(&app, &ehr).await;
    assert_eq!(written["version_uid"], json!(second));
    assert_eq!(written["change_type"], json!("251"), "{written}");
    assert!(
        written["committer"].to_string().contains("root"),
        "the server's committer for root: {written}"
    );

    let (status, _, answer) = put(
        &app,
        &ehr,
        "root",
        Some(&second),
        "return=representation",
        ("application/json", ehr_access(&settings).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let answer: Value = serde_json::from_str(&answer).expect("JSON");
    assert_eq!(answer["_type"], json!("EHR_ACCESS"), "{answer}");
    assert_eq!(answer["settings"], settings);
}

/// A gate-keeper the current settings name replaces them, keeping itself
/// named, and the version's committer is that caller (draft access control,
/// The Decision Procedure, Reading and Writing the Settings, item 1).
#[tokio::test]
async fn a_gate_keeper_replaces_the_settings() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let nurse = common::basic_person(&pool, "nurse").await;
    common::commit_access_settings(
        &svc,
        ehr.parse().expect("an EHR id"),
        common::access_settings("open", &[nurse]),
    )
    .await;
    let settings = common::access_settings("restricted", &[nurse]);
    let (status, headers, answer) = put(
        &app,
        &ehr,
        "nurse",
        Some(&version(&vo, 2)),
        "return=minimal",
        ("application/json", ehr_access(&settings).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    let third = version(&vo, 3);
    assert_eq!(
        headers.get(header::ETAG).and_then(|v| v.to_str().ok()),
        Some(format!("W/\"{third}\"").as_str())
    );
    let written = newest(&app, &ehr).await;
    assert_eq!(written["version_uid"], json!(third));
    assert!(
        written["committer"].to_string().contains("nurse"),
        "the server's committer for the nurse: {written}"
    );
    assert_eq!(written["settings"], settings);
}

/// An `If-Match` that names a version other than the current one is `412`
/// with the current version's `ETag`, and an absent one is `400`. Nothing is
/// committed.
#[tokio::test]
async fn a_stale_or_absent_if_match_is_refused() {
    let (_db, _pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let body = || {
        (
            "application/json",
            ehr_access(&common::access_settings("open", &[])).to_string(),
        )
    };
    let (status, headers, answer) = put(
        &app,
        &ehr,
        "root",
        Some(&version(&vo, 7)),
        "return=minimal",
        body(),
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{answer}");
    assert_eq!(
        headers.get(header::ETAG).and_then(|v| v.to_str().ok()),
        Some(format!("W/\"{}\"", version(&vo, 1)).as_str())
    );
    let (status, _, answer) = put(&app, &ehr, "root", None, "return=minimal", body()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(versions(&app, &ehr).await, 1);
}

/// A write to an EHR the store does not hold is `404`.
#[tokio::test]
async fn an_absent_ehr_is_404() {
    let (_db, _pool, _svc, app) = Box::pin(app()).await;
    let (status, _, answer) = put(
        &app,
        NOBODY,
        "root",
        Some(&version(NOBODY, 1)),
        "return=minimal",
        (
            "application/json",
            ehr_access(&common::access_settings("open", &[])).to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
}

/// A caller the current settings do not name a gate-keeper is refused with
/// `403`, as the contribution route refuses them, and nothing is committed.
#[tokio::test]
async fn a_caller_who_is_no_gate_keeper_is_refused() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let root = common::basic_person(&pool, "root").await;
    common::commit_access_settings(
        &svc,
        ehr.parse().expect("an EHR id"),
        common::access_settings("open", &[root]),
    )
    .await;
    let (status, _, answer) = put(
        &app,
        &ehr,
        "nurse",
        Some(&version(&vo, 2)),
        "return=minimal",
        (
            "application/json",
            ehr_access(&common::access_settings("open", &[])).to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert!(answer.contains("gate-keeper"), "{answer}");
    assert_eq!(versions(&app, &ehr).await, 2);
}

/// A body that is no `EHR_ACCESS` is `400`, one in canonical XML is `415`,
/// and settings whose directive names a party the store does not hold are
/// `422`. Nothing is committed.
#[tokio::test]
async fn a_body_that_is_no_valid_ehr_access_is_refused() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let first = version(&vo, 1);
    let (status, _, answer) = put(
        &app,
        &ehr,
        "root",
        Some(&first),
        "return=minimal",
        (
            "application/json",
            String::from("{\"_type\": \"EHR_ACCESS\""),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let (status, _, answer) = put(
        &app,
        &ehr,
        "root",
        Some(&first),
        "return=minimal",
        ("application/xml", String::from("<ehr_access/>")),
    )
    .await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{answer}");

    let nurse = common::basic_person(&pool, "nurse").await;
    let mut settings = common::access_settings("open", &[nurse]);
    settings["directives"] = json!([directive(
        "consent",
        "permit",
        &json!({ "applies_to": naming(NOBODY.parse().expect("a UUID")) }),
    )]);
    let (status, _, answer) = put(
        &app,
        &ehr,
        "root",
        Some(&first),
        "return=minimal",
        ("application/json", ehr_access(&settings).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(answer.contains(NOBODY), "the party is named: {answer}");
    assert_eq!(versions(&app, &ehr).await, 1);
}

/// A gate-keeper who hands the settings over may not read them any more, and
/// the write they asked the representation of is stored: it is answered as one,
/// with the version it made and without the settings (#8306).
#[tokio::test]
async fn a_replacement_its_writer_may_not_read_is_answered_as_stored() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let nurse = common::basic_person(&pool, "nurse").await;
    let successor = common::basic_person(&pool, "psychiatrist").await;
    common::commit_access_settings(
        &svc,
        ehr.parse().expect("an EHR id"),
        common::access_settings("open", &[nurse]),
    )
    .await;
    let settings = common::access_settings("open", &[successor]);
    let (status, headers, answer) = put(
        &app,
        &ehr,
        "nurse",
        Some(&version(&vo, 2)),
        "return=representation",
        ("application/json", ehr_access(&settings).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    assert_eq!(answer, "", "the settings are not theirs to read");
    let third = version(&vo, 3);
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    assert_eq!(header("etag"), Some(format!("W/\"{third}\"").as_str()));
    assert!(
        header("location").is_some_and(|at| at.ends_with(&third)),
        "the version it made: {headers:?}"
    );
    assert_eq!(header("preference-applied"), Some("return=minimal"));
    assert_eq!(versions(&app, &ehr).await, 3, "the replacement is stored");
}

/// A gate-keeper's CONTRIBUTION whose settings no longer name them is stored
/// and answered as stored, though they may not read it back (ITS-REST overview
/// `Requests_and_responses.md` §HTTP status codes, `201`).
#[tokio::test]
async fn a_contribution_its_writer_may_not_read_is_answered_as_stored() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    let nurse = common::basic_person(&pool, "nurse").await;
    let root = common::basic_person(&pool, "root").await;
    common::commit_access_settings(
        &svc,
        ehr.parse().expect("an EHR id"),
        common::access_settings("open", &[nurse]),
    )
    .await;
    let set = crate::ehr_access_gate::access_contribution_over(
        &json!({ "ehr_access": { "id": { "value": vo } } }),
        &common::access_settings("open", &[root]),
        2,
        "nurse",
    );
    let uri = format!("{BASE}/ehr/{ehr}/contribution");
    let request = common::req("POST", uri.clone())
        .auth(credential("nurse"))
        .prefer_representation()
        .json(set.to_string())
        .build();
    let (status, headers, said) = common::send(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_eq!(headers["preference-applied"], "return=minimal");
    let uid = common::etag_uid(&headers);
    assert!(
        headers[header::LOCATION]
            .to_str()
            .is_ok_and(|at| at.ends_with(&format!("{uri}/{uid}"))),
        "{headers:?}"
    );
    assert_eq!(versions(&app, &ehr).await, 3, "one version is stored");
    let uri = format!("{uri}/{uid}");
    let (status, said) = send(&app, "GET", &uri, "nurse", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{said}");
}

/// Our own design (#8361): an opt-out that the journal of withdrawals cannot
/// take is not committed, and the answer says so.
#[tokio::test]
async fn settings_the_journal_cannot_take_are_answered_503() {
    let (_db, pool, _svc, app) = Box::pin(app()).await;
    let (ehr, vo) = new_ehr(&app).await;
    sqlx::query("UPDATE clinical.withdrawal_head SET kept = true, refusing = true")
        .execute(&pool)
        .await
        .expect("the store notes it");
    let root = common::basic_person(&pool, "root").await;
    let body = ehr_access(&common::access_settings("open", &[root])).to_string();
    let (status, headers, answer) = put(
        &app,
        &ehr,
        "root",
        Some(&version(&vo, 1)),
        "return=minimal",
        ("application/json", body),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
    assert!(headers.contains_key(header::RETRY_AFTER));
    assert!(answer.contains("nothing was changed"), "{answer}");
    assert_eq!(versions(&app, &ehr).await, 1);
}
