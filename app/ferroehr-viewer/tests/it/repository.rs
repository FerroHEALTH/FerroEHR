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

use app::cdr::repository::{Step, Transfer};
use app::cdr::{Cdr, Credential, Failure, FailureKind};
use app::config::Config;
use ferrohealth_secret::secret::Secret;
use laravel::testing::{MakesHttpRequests as _, TestResponse};
use serde_json::{Value, json};
use stub_server::MockServer;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, carried};

/// Where the CDR serves its own extensions.
const EXTENSIONS: &str = "/ferroehr/rest/extensions/v1";

/// The invented physician.
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000003";

/// The invented id the issuer gives the physician.
const KEY: &str = "SYN-LOGIN-7731";

/// A stream of the CDR: `lines`, one JSON object each.
pub(crate) fn stream(lines: &[Value]) -> ResponseTemplate {
    let mut body = String::new();
    for line in lines {
        body.push_str(&line.to_string());
        body.push('\n');
    }
    ResponseTemplate::new(200).set_body_raw(body, "application/x-ndjson")
}

/// The line of a run the CDR finished, with what it left out.
fn summary(reports: &Value) -> Value {
    json!({"type": "summary", "ehrs": 2, "parties": 1, "reports": reports, "elapsed_ms": 12})
}

/// The lines the viewer answered.
fn steps(answer: &TestResponse) -> Vec<Value> {
    answer.assert_ok();
    answer
        .text()
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
        .collect()
}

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
        stream(&[
            json!({"type": "progress", "ehrs": 1, "ehrs_total": 2, "parties": 0}),
            summary(&json!([])),
        ]),
    )
    .await;
    assert_eq!(
        steps(&answer),
        [
            json!({"state": "running", "ehrs": 1, "ehrsTotal": 2, "parties": 0}),
            json!({"state": "read", "value": []}),
        ]
    );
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
        stream(&[summary(&json!([]))]),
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
        stream(&[summary(&json!([{
            "entity_type": "EHR",
            "entity_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
            "dump_status": false,
            "error": "an EHR with this id already exists",
        }]))]),
    )
    .await;
    assert_eq!(
        steps(&answer),
        [json!({
            "state": "read",
            "value": [{
                "kind": "EHR",
                "id": "7d44b88c-4199-4bad-97dc-d78268e01398",
                "taken": false,
                "error": "an EHR with this id already exists",
            }],
        })]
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
    assert_eq!(
        steps(&answer),
        [json!({"state": "failed", "failure": {"kind": "refused", "status": 500}})]
    );
}

#[tokio::test]
async fn work_that_stops_or_is_cut_off_is_no_success() {
    let running = json!({"type": "progress", "ehrs": 1, "ehrs_total": null, "parties": 0});
    let stopped =
        json!({"type": "error", "status": 400, "message": "segment-0000.json does not read"});
    for (lines, kind, status) in [
        (vec![running.clone(), stopped], "refused", Some(400)),
        (vec![running.clone()], "unreachable", None),
        (
            vec![running, json!("no line of a load")],
            "unreadable",
            None,
        ),
    ] {
        let answer = act(
            "/server/repository/load",
            &json!({"location": "/srv/dump"}),
            ("/admin/load", json!({"file_sys_loc": "/srv/dump"})),
            stream(&lines),
        )
        .await;
        assert_eq!(
            steps(&answer),
            [
                json!({"state": "running", "ehrs": 1, "ehrsTotal": null, "parties": 0}),
                json!({"state": "failed", "failure": {"kind": kind, "status": status}}),
            ]
        );
    }
}

#[tokio::test]
async fn an_answer_that_is_no_stream_is_no_success() {
    let answer = act(
        "/server/repository/load",
        &json!({"location": "/srv/dump"}),
        ("/admin/load", json!({"file_sys_loc": "/srv/dump"})),
        ResponseTemplate::new(200).set_body_json(json!([])),
    )
    .await;
    assert_eq!(
        steps(&answer),
        [json!({"state": "failed", "failure": {"kind": "unreadable", "status": null}})]
    );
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

/// A CDR that answers a load in `pieces` of its stream, `pause` apart, and
/// then keeps silent with the connection open.
async fn paced(pieces: Vec<String>, pause: Duration) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let address = listener.local_addr().expect("its address");
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("the viewer connects");
        let mut asked = [0_u8; 4096];
        let read = socket.read(&mut asked).await.expect("the request");
        assert!(read > 0, "the viewer asks");
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ntransfer-encoding: chunked\r\n\r\n")
            .await
            .expect("the head");
        for piece in pieces {
            tokio::time::sleep(pause).await;
            let chunk = format!("{:x}\r\n{piece}\r\n", piece.len());
            socket.write_all(chunk.as_bytes()).await.expect("a piece");
        }
        std::future::pending::<()>().await;
    });
    address
}

/// The steps of a load from the CDR at `address`, whose calls may take
/// `timeout`.
async fn loaded(address: std::net::SocketAddr, timeout: &str) -> Vec<Step> {
    let settings = Config::from_sources(
        Some(&format!(
            "[cdr]\nbase_url = \"http://{address}/ferroehr/rest/\"\ntimeout = \"{timeout}\"\n\n[sign_in]\nbasic = true\n"
        )),
        &BTreeMap::new(),
    )
    .expect("the file loads")
    .resolve()
    .expect("the file is valid");
    let mut work = Cdr::new(&settings.cdr)
        .expect("a client")
        .transfer(
            &Credential::bearer(Secret::new(ACCESS), std::net::Ipv4Addr::LOCALHOST.into()),
            &Transfer::Load {
                location: String::from("/srv/dump"),
            },
        )
        .await
        .expect("the load begins");
    let mut steps = Vec::new();
    while let Some(step) = work.next().await {
        steps.push(step);
    }
    steps
}

/// A load goes on for longer than one call may take while the CDR says that it
/// is at work, also when a line arrives in two pieces; a CDR that falls silent
/// ends it as no success.
#[tokio::test]
async fn a_load_outlives_the_limit_of_a_call_and_ends_with_a_silent_cdr() {
    let running = "{\"type\":\"progress\",\"ehrs\":1,\"ehrs_total\":2,\"parties\":0}\n";
    let (head, tail) = running.split_at(20);
    let mut pieces: Vec<String> = vec![running.to_owned(); 6];
    pieces.push(head.to_owned());
    pieces.push(tail.to_owned());
    let at_work = Step::Running {
        ehrs: 1,
        ehrs_total: Some(2),
        parties: 0,
    };

    let mut finished = pieces.clone();
    finished.push(format!("{}\n", summary(&json!([]))));
    let address = paced(finished, Duration::from_millis(300)).await;
    let mut expected = vec![at_work.clone(); 7];
    expected.push(Step::Read { value: Vec::new() });
    assert_eq!(loaded(address, "2s").await, expected);

    let address = paced(pieces, Duration::ZERO).await;
    let mut expected = vec![at_work; 7];
    expected.push(Step::Failed {
        failure: Failure {
            kind: FailureKind::Unreachable,
            status: None,
        },
    });
    assert_eq!(loaded(address, "500ms").await, expected);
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
