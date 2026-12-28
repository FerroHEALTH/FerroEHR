// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A COMPOSITION route given the id of another kind of object of the same EHR
//! answers as for an id that names nothing: `GET /ehr` shows the ids of the
//! `EHR_STATUS` and the `EHR_ACCESS`, and only those who may commit the
//! settings read the latter (draft access control decision procedure, Reading
//! and Writing the Settings). ITS-REST,
//! `404_unknown_ehr_id_or_versioned_object_uid.yaml` and
//! `404_unknown_ehr_id_or_uid_based_id.yaml`: the route names a COMPOSITION, so
//! another object is one it does not hold.

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode, header};
use serde_json::Value;

use crate::access_evaluator_http::{app, credential, ehr_with_composition, send};
use crate::common;
use crate::common::{BASE, EXT};

/// The status, `ETag` and problem of `nurse`'s `method path`, with `object`
/// written as `{id}` and without the request's own id.
async fn answer(
    app: &Router,
    (method, path): (&str, &str),
    if_match: Option<&str>,
    body: Option<&Value>,
    object: &str,
) -> (StatusCode, Option<String>, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, credential("nurse"))
        .header(header::ACCEPT, "application/json")
        .header("Prefer", "return=representation");
    if let Some(version) = if_match {
        request = request.header(header::IF_MATCH, format!("\"{version}\""));
    }
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    }
    .expect("a request");
    let (status, headers, text) = common::send(app, request).await;
    let etag = headers
        .get(header::ETAG)
        .and_then(|etag| etag.to_str().ok())
        .map(str::to_owned);
    let mut problem: Value =
        serde_json::from_str(&text.replace(object, "{id}")).unwrap_or(Value::Null);
    if let Some(members) = problem.as_object_mut() {
        members.remove("instance");
    }
    (status, etag, problem)
}

/// Every COMPOSITION route that takes an object id, given the `EHR_ACCESS` and
/// the `EHR_STATUS` of the EHR, answers what it answers for an unknown id: a
/// `404` that names no version.
#[tokio::test]
async fn a_composition_route_given_another_kind_answers_as_for_an_unknown_id() {
    let (_db, _pool, _svc, app) = Box::pin(app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    let (status, body) = send(
        &app,
        "GET",
        &format!("{BASE}/ehr/{ehr}"),
        "nurse",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let read: Value = serde_json::from_str(&body).expect("an EHR");
    let object = |member: &str| {
        read[member]["id"]["value"]
            .as_str()
            .expect("an object id")
            .to_owned()
    };
    let unknown = uuid::Uuid::now_v7().to_string();
    let mut composition = common::ips_canonical_composition();
    composition
        .as_object_mut()
        .expect("a COMPOSITION")
        .remove("uid");
    let system = ferroehr::service::DEFAULT_SYSTEM_ID;

    for (kind, id) in [
        ("EHR_ACCESS", object("ehr_access")),
        ("EHR_STATUS", object("ehr_status")),
    ] {
        for (method, at, version) in [
            ("GET", "versioned_composition/{id}", None),
            ("GET", "versioned_composition/{id}/revision_history", None),
            ("GET", "versioned_composition/{id}/version", None),
            ("GET", "composition/{id}", None),
            ("GET", "composition/{id}/tags", None),
            ("PUT", "composition/{id}", Some("99")),
            ("PUT", "composition/{id}", Some("1")),
            ("DELETE", "composition/{id}::{system}::1", None),
            ("DELETE", "composition/{id}::{system}::99", None),
        ] {
            let mut answers = Vec::new();
            for object in [id.as_str(), unknown.as_str()] {
                let path = format!(
                    "{BASE}/ehr/{ehr}/{}",
                    at.replace("{id}", object).replace("{system}", system)
                );
                let if_match = version.map(|version| format!("{object}::{system}::{version}"));
                let body = (method == "PUT").then_some(&composition);
                answers
                    .push(answer(&app, (method, &path), if_match.as_deref(), body, object).await);
            }
            let case = format!("{method} {at} {version:?} with the id of the {kind}");
            assert_eq!(answers[0].0, StatusCode::NOT_FOUND, "{case}: {answers:?}");
            assert_eq!(answers[0].1, None, "{case} names no version");
            assert_eq!(answers[0], answers[1], "{case}");
        }
    }
}

/// The release of a held composition, FerroEHR's own extension, given another
/// kind of object answers as for an unknown id.
#[tokio::test]
async fn a_release_given_another_kind_answers_as_for_an_unknown_id() {
    let (_db, _pool, svc, app) = Box::pin(app()).await;
    let (ehr, _) = ehr_with_composition(&app).await;
    let ehr_id = ehr.parse().expect("an EHR id");
    let read = openehr_its::json::to_canonical_value(
        &svc.ehr_read(ehr_id).await.expect("the EHR reads").body,
    );
    let access = read["ehr_access"]["id"]["value"]
        .as_str()
        .expect("the EHR_ACCESS id")
        .to_owned();
    let unknown = uuid::Uuid::now_v7().to_string();
    let mut answers = Vec::new();
    for object in [access.as_str(), unknown.as_str()] {
        let path = format!("{EXT}/ehr/{ehr}/versioned_composition/{object}/access-delay/release");
        answers.push(answer(&app, ("POST", &path), None, None, object).await);
    }
    assert_eq!(answers[0].0, StatusCode::NOT_FOUND, "{answers:?}");
    assert_eq!(answers[0], answers[1]);
}
