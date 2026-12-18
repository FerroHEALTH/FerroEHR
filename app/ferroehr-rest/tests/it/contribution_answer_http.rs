// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A CONTRIBUTION commit under `return=representation` answers, in every
//! form the endpoint answers, the bytes its read serves in that form (#7742),
//! over the assembled router with the access evaluator. ITS-REST `ehr.md`
//! (POST CONTRIBUTION) requires the CONTRIBUTION in the body; how it is built
//! is our own design.

use axum::body::Body;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use crate::access_evaluator_http::{app, credential, ehr_with_composition};
use crate::common::{self, BASE};

/// The forms a CONTRIBUTION is answered in.
const FORMS: [&str; 4] = [
    "application/json",
    "application/xml",
    "application/openehr.wt.flat+json",
    "application/openehr.wt.structured+json",
];

/// A CONTRIBUTION creating the IPS composition `copies` times.
fn contribution(copies: usize) -> Value {
    let coded = |code: &str, value: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": value,
            "defining_code": { "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                "code_string": code } })
    };
    let committer = json!({ "_type": "PARTY_IDENTIFIED",
        "identifiers": [{ "_type": "DV_IDENTIFIER",
            "issuer": ferroehr::service::DEFAULT_SYSTEM_ID, "id": "root" }] });
    let member = json!({
        "_type": "ORIGINAL_VERSION",
        "commit_audit": { "change_type": coded("249", "creation"), "committer": committer },
        "lifecycle_state": coded("532", "complete"),
        "data": common::ips_canonical_composition(),
    });
    json!({
        "_type": "CONTRIBUTION",
        "versions": vec![member; copies],
        "audit": { "change_type": coded("249", "creation"), "committer": committer },
    })
}

/// `method uri` as the administrator, accepting `accept`, with `body`: its
/// status, headers and body.
async fn exchange(
    app: &axum::Router,
    (method, uri): (&str, String),
    accept: &str,
    body: Option<String>,
) -> (StatusCode, http::HeaderMap, String) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, credential("root"))
        .header(header::ACCEPT, accept)
        .header("Prefer", "return=representation");
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body)),
        None => request.body(Body::empty()),
    }
    .unwrap();
    common::send(app, request).await
}

/// In each form, the answer of a CONTRIBUTION of one and of two compositions
/// is the bytes its read serves, of the same content type.
#[tokio::test]
async fn a_contribution_answers_the_bytes_its_read_serves_in_every_form() {
    let (_db, _pool, _svc, app) = app().await;
    let (ehr, _) = ehr_with_composition(&app).await;
    for accept in FORMS {
        for copies in [1, 2] {
            let (status, posted, answer) = exchange(
                &app,
                ("POST", format!("{BASE}/ehr/{ehr}/contribution")),
                accept,
                Some(contribution(copies).to_string()),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "{accept}: {answer}");
            let location = posted
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .expect("a Location")
                .to_owned();
            let path = location
                .find(BASE)
                .and_then(|at| location.get(at..))
                .expect("the Location names the API path")
                .to_owned();
            let (status, read, served) = exchange(&app, ("GET", path), accept, None).await;
            assert_eq!(status, StatusCode::OK, "{accept}: {served}");
            assert_eq!(answer, served, "{accept}, {copies} members");
            assert_eq!(
                posted.get(header::CONTENT_TYPE),
                read.get(header::CONTENT_TYPE),
                "{accept}"
            );
        }
    }
}
