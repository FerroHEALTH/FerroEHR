// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The dump and the load of the repository and the change of a person's
//! binding key, each held to the address and the body the CDR's served
//! `OpenAPI` document gives.
#![expect(
    clippy::disallowed_types,
    reason = "the bodies are held to the served document as the JSON they are on the wire"
)]

use std::collections::BTreeMap;
use std::time::Duration;

use app::cdr::repository::Transfer;
use app::cdr::{Cdr, Credential};
use app::config::Config;
use ferrohealth_secret::secret::Secret;
use laravel::testing::{MakesHttpRequests as _, TestResponse};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::stub::Stub;
use crate::support::{ACCESS, SESSION_COOKIE, Viewer, carried};

/// Where the CDR serves its own extensions.
const EXTENSIONS: &str = "/ferroehr/rest/extensions/v1";

/// The invented physician.
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000003";

/// The invented id the issuer gives the physician.
const KEY: &str = "SYN-LOGIN-7731";

/// Posts `sent` to the viewer's `page`, for which the CDR answers `asked` at
/// `served` with `answer`.
async fn act(
    page: &str,
    sent: &Value,
    (served, asked): (&str, Value),
    answer: ResponseTemplate,
) -> TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!("{EXTENSIONS}{served}")))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(asked))
        .respond_with(answer)
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(page)
        .json(sent)
        .cookie(SESSION_COOKIE, &session)
        .await
}

#[tokio::test]
async fn a_dump_names_its_location_content_and_container() {
    let answer = act(
        "/server/repository/dump",
        &json!({"location": "/srv/dump", "format": "openehr_canonical_xml", "compression": "7z"}),
        (
            "/admin/dump",
            json!({
                "file_sys_loc": "/srv/dump",
                "logical_format": "openehr_canonical_xml",
                "compression_format": "7z",
            }),
        ),
        ResponseTemplate::new(200).set_body_json(json!([])),
    )
    .await;
    answer.assert_ok();
    answer.assert_json_path("state", "read");
    answer.assert_json_path("value", json!([]));
}

#[tokio::test]
async fn a_dump_of_loose_files_names_no_container() {
    act(
        "/server/repository/dump",
        &json!({"location": "/srv/dump", "format": "openehr_canonical_json"}),
        (
            "/admin/dump",
            json!({"file_sys_loc": "/srv/dump", "logical_format": "openehr_canonical_json"}),
        ),
        ResponseTemplate::new(200).set_body_json(json!([])),
    )
    .await
    .assert_ok();
}

#[tokio::test]
async fn a_load_answers_what_the_cdr_left_out() {
    let answer = act(
        "/server/repository/load",
        &json!({"location": "/srv/dump"}),
        ("/admin/load", json!({"file_sys_loc": "/srv/dump"})),
        ResponseTemplate::new(200).set_body_json(json!([{
            "entity_type": "EHR",
            "entity_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
            "dump_status": false,
            "error": "an EHR with this id already exists",
        }])),
    )
    .await;
    answer.assert_ok();
    answer.assert_json_path(
        "value",
        json!([{
            "kind": "EHR",
            "id": "7d44b88c-4199-4bad-97dc-d78268e01398",
            "taken": false,
            "error": "an EHR with this id already exists",
        }]),
    );
}

#[tokio::test]
async fn a_load_the_cdr_refuses_answers_its_status() {
    let answer = act(
        "/server/repository/load",
        &json!({"location": "/srv/none"}),
        ("/admin/load", json!({"file_sys_loc": "/srv/none"})),
        ResponseTemplate::new(500),
    )
    .await;
    answer.assert_ok();
    answer.assert_json_path("state", "failed");
    answer.assert_json_path("failure.status", 500);
}

#[tokio::test]
async fn a_dump_past_the_limit_of_the_cdr_is_its_status_and_no_success() {
    let answer = act(
        "/server/repository/dump",
        &json!({"location": "/srv/dump", "format": "openehr_canonical_json"}),
        (
            "/admin/dump",
            json!({"file_sys_loc": "/srv/dump", "logical_format": "openehr_canonical_json"}),
        ),
        ResponseTemplate::new(503),
    )
    .await;
    answer.assert_ok();
    answer.assert_json_path("state", "failed");
    answer.assert_json_path("failure.status", 503);
}

#[tokio::test]
async fn a_dump_with_no_location_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!("{EXTENSIONS}/admin/dump")))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/server/repository/dump")
        .header("referer", "http://localhost/server/repository")
        .form([("location", " "), ("format", "openehr_canonical_json")])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid(&["location"]);
}

#[tokio::test]
async fn a_load_has_a_limit_of_its_own() {
    let cdr = Stub::from(MockServer::start().await);
    Mock::given(method("POST"))
        .and(path(format!("{EXTENSIONS}/admin/load")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([]))
                .set_delay(Duration::from_millis(300)),
        )
        .expect(1)
        .mount(&cdr)
        .await;
    let settings = Config::from_sources(
        Some(&format!(
            "[cdr]\nbase_url = \"{}/ferroehr/rest/\"\ntimeout = \"50ms\"\n\n[sign_in]\nbasic = true\n",
            cdr.uri()
        )),
        &BTreeMap::new(),
    )
    .expect("the file loads")
    .resolve()
    .expect("the file is valid");
    let left_out = Cdr::new(&settings.cdr)
        .expect("a client")
        .transfer(
            &Credential::bearer(Secret::new(ACCESS), std::net::Ipv4Addr::LOCALHOST.into()),
            &Transfer::Load {
                location: String::from("/srv/dump"),
            },
        )
        .await
        .expect("the load outlives the limit of another call");
    assert_eq!(left_out, Vec::new());
}

/// Gives the physician the invented key, which the CDR answers with `status`.
async fn rekey(status: u16) -> TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!("{EXTENSIONS}/admin/party/binding-key")))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(json!({
            "party_id": PERSON,
            "issuer": "https://login.example/tenant",
            "id": KEY,
        })))
        .respond_with(ResponseTemplate::new(status))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/parties/{PERSON}/binding-key"))
        .header("referer", format!("http://localhost/parties/{PERSON}"))
        .form([("issuer", "https://login.example/tenant"), ("key", KEY)])
        .cookie(SESSION_COOKIE, &session)
        .await
}

#[tokio::test]
async fn a_new_binding_key_goes_back_to_the_person() {
    let answer = rekey(204).await;
    answer.assert_redirect_to(format!("/parties/{PERSON}"));
    assert!(
        !carried(&answer).contains(KEY),
        "the answer carries the binding key"
    );
}

#[tokio::test]
async fn a_binding_key_the_cdr_refuses_comes_back_with_its_status() {
    let answer = rekey(409).await;
    answer.assert_invalid_messages(&[("cdr", "refused:409")]);
    assert!(
        !carried(&answer).contains(KEY),
        "the answer carries the binding key"
    );
}
