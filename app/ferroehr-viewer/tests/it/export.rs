// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A query's whole result as a file, over a `wiremock` CDR.
//!
//! The run is sent without a window (ITS-REST 1.1.0 Query API), the JSON is
//! the CDR's answer byte for byte, and a refusal is a status and never a
//! file.

use std::collections::BTreeMap;

use http::StatusCode;
use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// An invented query over every EHR's compositions.
const AQL: &str = "SELECT e/ehr_id/value AS ehr FROM EHR e CONTAINS COMPOSITION c \
                   WHERE c/context/start_time/value >= $since";

/// The ad hoc endpoint of the CDR.
const AD_HOC: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// An invented stored query.
const NAME: &str = "org.example.vitals::latest_blood_pressure";

/// An export as the editor posts it.
#[derive(Serialize)]
struct Export<'a> {
    format: &'a str,
    aql: &'a str,
    parameters: BTreeMap<&'a str, &'a str>,
}

/// An export as a stored query's Run tab posts it.
#[derive(Serialize)]
struct StoredExport<'a> {
    format: &'a str,
    mode: &'a str,
    version: &'a str,
    parameters: BTreeMap<&'a str, &'a str>,
}

/// The body of an ad hoc run without a window.
#[derive(Serialize)]
struct Unwindowed<'a> {
    q: &'a str,
    query_parameters: BTreeMap<&'a str, &'a str>,
}

/// The body of a stored run without a window.
#[derive(Serialize)]
struct Bound<'a> {
    query_parameters: BTreeMap<&'a str, &'a str>,
}

/// The one value both queries compare.
fn since() -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([("since", "2026-11-01")])
}

/// The export of [`AQL`] as `format`.
fn export(format: &str) -> Export<'_> {
    Export {
        format,
        aql: AQL,
        parameters: since(),
    }
}

/// A signed-in viewer whose CDR answers `answer` to the run of [`AQL`]
/// without a window alone, and its session.
async fn answering(answer: ResponseTemplate) -> (Viewer, String) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AD_HOC))
        .and(body_json(Unwindowed {
            q: AQL,
            query_parameters: since(),
        }))
        .respond_with(answer)
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    (viewer, session)
}

#[tokio::test]
async fn an_export_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .post("/queries/export")
        .json(export("json"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_json_is_the_result_set_the_cdr_answered() {
    let answered = fixture("aql-run.json").expect("a fixture");
    let (viewer, session) =
        answering(ResponseTemplate::new(200).set_body_raw(answered.clone(), "application/json"))
            .await;
    let file = viewer
        .app
        .post("/queries/export")
        .cookie(SESSION_COOKIE, &session)
        .json(export("json"))
        .await;
    file.assert_ok();
    assert_eq!(file.text().as_bytes(), AsRef::<[u8]>::as_ref(&answered));
    file.assert_header("cache-control", "no-store");
    let named = file.header("content-disposition").expect("a file name");
    assert!(
        named.starts_with("attachment; filename=\"query-result-") && named.ends_with(".json\""),
        "{named}"
    );
    assert!(
        !named.contains("7d2f9a1c"),
        "the name says nothing of whose rows they are"
    );
}

#[tokio::test]
async fn the_csv_has_the_columns_and_a_line_per_row() {
    let (viewer, session) = answering(ResponseTemplate::new(200).set_body_raw(
        r#"{"q":"","columns":[{"name":"ehr"},{"name":"note"}],"rows":[["a","=1+1"],["b",null]]}"#,
        "application/json",
    ))
    .await;
    let file = viewer
        .app
        .post("/queries/export")
        .cookie(SESSION_COOKIE, &session)
        .json(export("csv"))
        .await;
    file.assert_ok();
    file.assert_header("content-type", "text/csv; charset=utf-8; header=present");
    file.assert_header("cache-control", "no-store");
    assert_eq!(file.text(), "ehr,note\r\na,'=1+1\r\nb,\r\n");
}

#[tokio::test]
async fn a_refused_export_is_its_status_and_no_file() {
    for (answered, shown) in [
        (400, StatusCode::BAD_REQUEST),
        (401, StatusCode::FORBIDDEN),
        (403, StatusCode::FORBIDDEN),
        (500, StatusCode::INTERNAL_SERVER_ERROR),
    ] {
        let (viewer, session) = answering(ResponseTemplate::new(answered)).await;
        let refused = viewer
            .app
            .post("/queries/export")
            .cookie(SESSION_COOKIE, &session)
            .json(export("csv"))
            .await;
        assert_eq!(refused.status(), shown, "the CDR answered {answered}");
        assert!(refused.header("content-disposition").is_none());
        assert!(
            refused.text().contains(&format!("\"status\":{answered}")),
            "the page can say which status it was"
        );
    }
}

#[tokio::test]
async fn a_stored_query_is_exported_through_its_own_endpoint() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let answered = fixture("stored-query-run.json").expect("a fixture");
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/query/{NAME}/1.0.0"
        )))
        .and(body_json(Bound {
            query_parameters: since(),
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(answered.clone(), "application/json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let file = viewer
        .app
        .post(format!("/queries/stored/{NAME}/export"))
        .cookie(SESSION_COOKIE, &session)
        .json(StoredExport {
            format: "json",
            mode: "exact",
            version: "1.0.0",
            parameters: since(),
        })
        .await;
    file.assert_ok();
    assert_eq!(file.text().as_bytes(), AsRef::<[u8]>::as_ref(&answered));
}
