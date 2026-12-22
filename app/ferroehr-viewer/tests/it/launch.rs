// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The SMART EHR launch of an app from a patient's record through
//! FerroSMART's EHR launch API (SMART App Launch 2.2.0, Launch App: EHR
//! Launch), against a stub provider and a stub CDR.

use std::collections::BTreeMap;

use http::StatusCode;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{LAUNCH_BASE, LAUNCH_URL, SESSION_COOKIE, Viewer, fixture};

const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The record's subject, as `ehr-status.json` names it.
const SUBJECT: &str = "SYN-000-4821";

/// The `launch` value the stub provider registers.
const LAUNCHED: &str = "synthetic-launch-value";

/// Serves the record's `EHR_STATUS` from its fixture.
async fn serve_status(viewer: &Viewer) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("ehr-status.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
}

/// The launch of `app` from the record, as the record's menu posts it.
async fn post_launch(viewer: &Viewer, session: &str, app: &str) -> laravel::testing::TestResponse {
    viewer
        .app
        .post(format!("/patients/{EHR}/launch"))
        .header("referer", format!("http://localhost/patients/{EHR}"))
        .header("x-inertia", "true")
        .form(BTreeMap::from([("app", app)]))
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn every_page_names_the_apps_by_name_and_client_alone() {
    let viewer = Viewer::launching(&[]).await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("launchApps", 1)
        .equals("launchApps.0.name", "Growth chart")
        .equals("launchApps.0.clientId", "growth-chart");
    assert!(
        !page.text().contains(LAUNCH_URL),
        "the page carries no launch URL"
    );
}

#[tokio::test]
async fn a_viewer_with_no_app_offers_no_launch() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_inertia().has_count("launchApps", 0);
    post_launch(&viewer, &session, "growth-chart")
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_launch_registers_the_record_and_sends_the_browser_to_the_app() {
    let viewer = Viewer::launching(&["example.mrn"])
        .await
        .expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    let ehr = format!("ehrId={EHR}");
    let patient = format!("patient={SUBJECT}");
    viewer
        .provider
        .serve_launch(
            &[
                "client_assertion_type=urn%3Aietf%3Aparams%3Aoauth%3Aclient-assertion-type%3Ajwt-bearer",
                "client_assertion=",
                "app_client_id=growth-chart",
                "resource=https%3A%2F%2Fcdr.example.org%2Fferroehr%2Frest%2Fopenehr%2Fv1",
                &ehr,
                &patient,
                "need_patient_banner=false",
            ],
            201,
            &format!(r#"{{"launch":"{LAUNCHED}","expires_in":60}}"#),
        )
        .await
        .expect("the launch API");
    let answer = post_launch(&viewer, &session, "growth-chart").await;
    answer.assert_status(StatusCode::CONFLICT);
    let mut expected = url::Url::parse(LAUNCH_URL).expect("a URL");
    expected
        .query_pairs_mut()
        .append_pair("iss", LAUNCH_BASE)
        .append_pair("launch", LAUNCHED);
    assert_eq!(answer.header("x-inertia-location"), Some(expected.as_str()));
}

#[tokio::test]
async fn a_subject_of_another_namespace_is_sent_as_no_patient() {
    let viewer = Viewer::launching(&["another.namespace"])
        .await
        .expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    let ehr = format!("ehrId={EHR}");
    viewer
        .provider
        .serve_launch(&[&ehr], 201, &format!(r#"{{"launch":"{LAUNCHED}"}}"#))
        .await
        .expect("the launch API");
    let answer = post_launch(&viewer, &session, "growth-chart").await;
    answer.assert_status(StatusCode::CONFLICT);
    let posted = viewer.provider.launch_posts().await;
    assert_eq!(posted.len(), 1);
    assert!(
        posted.iter().all(|form| !form.contains("patient=")),
        "no patient is sent for a subject outside the configured namespaces"
    );
}

#[tokio::test]
async fn a_refused_launch_comes_back_with_its_status() {
    let viewer = Viewer::launching(&[]).await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    viewer
        .provider
        .serve_launch(&[], 400, r#"{"error":"invalid_client"}"#)
        .await
        .expect("the launch API");
    post_launch(&viewer, &session, "growth-chart")
        .await
        .assert_invalid_messages(&[("launch", "refused:400")]);
}

#[tokio::test]
async fn an_app_the_viewer_does_not_offer_is_refused() {
    let viewer = Viewer::launching(&[]).await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    post_launch(&viewer, &session, "another-app")
        .await
        .assert_invalid_messages(&[("launch", "unknown")]);
}

#[tokio::test]
async fn a_status_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::launching(&[]).await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    post_launch(&viewer, &session, "growth-chart")
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn a_launch_is_behind_the_sign_in() {
    let viewer = Viewer::launching(&[]).await.expect("the viewer starts");
    let answer = viewer
        .app
        .post(format!("/patients/{EHR}/launch"))
        .form(BTreeMap::from([("app", "growth-chart")]))
        .await;
    assert_ne!(
        answer.status(),
        StatusCode::CONFLICT,
        "no launch without a session"
    );
}
