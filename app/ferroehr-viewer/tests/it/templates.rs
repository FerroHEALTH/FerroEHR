// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template list over a `wiremock` CDR: both releases' lists, each
//! template's archetypes from its web template or its ADL 2 operational
//! template, and its compositions by AQL (ITS-REST 1.1.0 Definition and
//! Query APIs).

use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_partial_json, body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture, sign_in_to};

/// Where the CDR answers an ad hoc query.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// The Definition API's templates at the CDR.
const TEMPLATES: &str = "/ferroehr/rest/openehr/v1/definition/template";

/// An ad hoc query's text.
#[derive(Serialize)]
struct Asked<'a> {
    q: &'a str,
}

/// Serves each template's archetypes and compositions, and the templates
/// in use.
async fn serve_counts(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    for id in [
        "Example%20vital%20signs.v1",
        "Example%20laboratory%20report.v2",
        "Example%20medication%20list.v1",
    ] {
        Mock::given(method("GET"))
            .and(path(format!("{TEMPLATES}/adl1.4/{id}")))
            .and(header("accept", "application/openehr.wt+json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(fixture("web-template.json")?, "application/json"),
            )
            .mount(&viewer.cdr)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(format!(
            "{TEMPLATES}/adl2/openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0"
        )))
        .and(header("accept", "application/json"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("template-opt2.json")?, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains("SELECT COUNT(c/uid/value)"))
        .and(body_string_contains("Example vital signs.v1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("count-compositions.json")?, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_partial_json(Asked {
            q: app::cdr::templates::IN_USE,
        }))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("templates-in-use.json")?, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

#[tokio::test]
async fn the_template_list_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/templates")
        .await
        .assert_redirect_to(sign_in_to("/templates"));
}

#[tokio::test]
async fn the_list_holds_both_releases_with_their_counts() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures");
    serve_counts(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/templates")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Templates")
        .has_count("templates.listing.value.rows", 4)
        .equals("templates.listing.value.total", 4)
        .equals(
            "templates.listing.value.rows.2.id",
            "Example vital signs.v1",
        )
        .equals("templates.listing.value.rows.2.adl", "1.4")
        .equals("templates.listing.value.rows.2.archetypes", 3)
        .equals("templates.listing.value.rows.2.compositions", 486_213)
        .equals("templates.listing.value.rows.3.adl", "2")
        .equals("templates.listing.value.rows.3.archetypes", 3);
}

#[tokio::test]
async fn a_count_the_cdr_does_not_answer_is_unknown_never_zero() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures");
    serve_counts(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/templates")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals(
            "templates.listing.value.rows.0.id",
            "Example laboratory report.v2",
        )
        .equals(
            "templates.listing.value.rows.0.compositions",
            serde_json::Value::Null,
        );
}

#[tokio::test]
async fn a_term_and_a_release_narrow_the_list() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures");
    serve_counts(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/templates?q=VITAL&adl=1.4")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("templates.search", "VITAL")
        .equals("templates.adl", "1.4")
        .has_count("templates.listing.value.rows", 1)
        .equals(
            "templates.listing.value.rows.0.id",
            "Example vital signs.v1",
        );
}

#[tokio::test]
async fn in_use_keeps_the_templates_a_composition_uses() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures");
    serve_counts(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/templates?inUse=false")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("templates.inUse", false)
        .has_count("templates.listing.value.rows", 2)
        .equals(
            "templates.listing.value.rows.0.id",
            "Example medication list.v1",
        );
}

#[tokio::test]
async fn a_refused_list_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/templates")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("templates.listing.state", "failed")
        .equals("templates.listing.failure.status", 403);
}
