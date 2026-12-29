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

/// A version read as canonical XML holds every attribute its sender stated beside a
/// change type and a lifecycle state (RM `data_types` `DV_TEXT`, `CODE_PHRASE`; #8567).
#[tokio::test]
async fn a_version_as_xml_holds_what_was_stated_beside_its_codes() {
    let (_db, _pool, _svc, app) = app().await;
    let (ehr, _) = ehr_with_composition(&app).await;
    let phrase = |terminology: &str, code: &str| {
        json!({ "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology },
            "code_string": code })
    };
    let mut body = contribution(1);
    for at in ["lifecycle_state", "commit_audit/change_type"] {
        let code = body
            .pointer_mut(&format!("/versions/0/{at}"))
            .expect("the code");
        code["language"] = phrase("ISO_639-1", "nl");
        code["encoding"] = phrase("IANA_character-sets", "UTF-8");
        code["formatting"] = json!("plain_no_newlines");
        code["hyperlink"] = json!({ "_type": "DV_URI", "value": "https://example.org/code" });
        code["mappings"] = json!([{ "_type": "TERM_MAPPING", "match": "=",
            "target": phrase("local_codes", "A1") }]);
        code["defining_code"]["preferred_term"] = json!("the preferred term");
    }
    let (status, _, answer) = exchange(
        &app,
        ("POST", format!("{BASE}/ehr/{ehr}/contribution")),
        "application/json",
        Some(body.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let answer: Value = serde_json::from_str(&answer).expect("a CONTRIBUTION");
    let uid = answer["versions"][0]["id"]["value"]
        .as_str()
        .expect("a uid");
    let object = uid.split("::").next().expect("an object id");
    let uri = format!("{BASE}/ehr/{ehr}/versioned_composition/{object}/version/{uid}");
    let (status, _, xml) = exchange(&app, ("GET", uri), "application/xml", None).await;
    assert_eq!(status, StatusCode::OK, "{xml}");
    for element in ["lifecycle_state", "change_type"] {
        let (_, from) = xml.split_once(&format!("<{element}")).expect(element);
        let (code, _) = from.split_once(&format!("</{element}>")).expect(element);
        for held in [
            ">nl<",
            ">UTF-8<",
            ">plain_no_newlines<",
            ">https://example.org/code<",
            ">A1<",
            ">the preferred term<",
        ] {
            assert!(code.contains(held), "{element} holds {held}: {code}");
        }
    }
}
