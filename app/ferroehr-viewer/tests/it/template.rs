// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A template's page over a `wiremock` CDR: its tree and web template from
//! the web template, its source as the OPT, the ADL 2 conversion or the ADL 2
//! source, the download, an example composition (ITS-REST 1.1.0 Definition
//! API), and its deletion through the CDR's own admin route.

use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The ADL 1.4 template the pages show, as its path segment.
const VITALS: &str =
    "/ferroehr/rest/openehr/v1/definition/template/adl1.4/Example%20vital%20signs.v1";

/// The ADL 2 template the pages show.
const PROBLEMS: &str = "/ferroehr/rest/openehr/v1/definition/template/adl2/openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0";

/// Serves `fixture` as `media` at `at` for an `Accept` of `accept`.
async fn serve(
    viewer: &Viewer,
    at: &str,
    accept: &str,
    file: &str,
    media: &str,
) -> Result<(), Box<dyn Error>> {
    Mock::given(method("GET"))
        .and(path(at))
        .and(header("accept", accept))
        .respond_with(ResponseTemplate::new(200).set_body_raw(fixture(file)?, media))
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

/// The ADL 1.4 template converted to ADL 2, the CDR's own extension.
const VITALS_ADL2: &str =
    "/ferroehr/rest/extensions/v1/definition/template/adl1.4/Example%20vital%20signs.v1/adl2";

/// The CDR's admin address of the ADL 1.4 template.
const ADMIN_VITALS: &str = "/ferroehr/rest/extensions/v1/admin/template/Example%20vital%20signs.v1";

/// A signed-in viewer over the fixtures and both templates' reads.
async fn signed_in() -> Result<(Viewer, String), Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    viewer.serve_fixtures().await?;
    serve(
        &viewer,
        VITALS,
        "application/openehr.wt+json",
        "web-template.json",
        "application/json",
    )
    .await?;
    serve(
        &viewer,
        VITALS,
        "application/xml",
        "template.opt",
        "application/xml",
    )
    .await?;
    serve(
        &viewer,
        VITALS_ADL2,
        "application/json",
        "template-adl2-conversion.json",
        "application/json",
    )
    .await?;
    serve(
        &viewer,
        PROBLEMS,
        "text/plain",
        "template.adlt",
        "text/plain",
    )
    .await?;
    serve(
        &viewer,
        PROBLEMS,
        "application/json",
        "template-opt2.json",
        "application/json",
    )
    .await?;
    Ok((viewer, session))
}

#[tokio::test]
async fn a_template_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/templates/Example%20vital%20signs.v1")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_tree_holds_every_node_of_the_web_template() {
    let (viewer, session) = signed_in().await.expect("the viewer serves");
    let page = viewer
        .app
        .get("/templates/Example%20vital%20signs.v1")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Template")
        .equals("template.tab", "tree")
        .equals("template.id", "Example vital signs.v1")
        .equals("template.header.value.adl", "1.4")
        .equals("template.header.value.archetypes", 3)
        .has_count("template.nodes.value", 9)
        .equals(
            "template.nodes.value.2.flatPath",
            "example_vital_signs/blood_pressure/systolic",
        )
        .equals("template.nodes.value.2.units.0.code", "mm[Hg]")
        .equals("template.nodes.value.2.units.0.range.min", "0")
        .equals("template.nodes.value.2.units.0.range.max", "1000")
        .equals("template.nodes.value.2.range", ())
        .equals("template.web", serde_json::Value::Null)
        .equals("template.source", serde_json::Value::Null);
}

#[tokio::test]
async fn the_web_template_tab_carries_its_facts() {
    let (viewer, session) = signed_in().await.expect("the viewer serves");
    let page = viewer
        .app
        .get("/templates/Example%20vital%20signs.v1/web")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("template.tab", "web")
        .equals("template.web.version", "2.3")
        .equals("template.web.languages", ["en", "nl"])
        .has_count("template.nodes.value", 9);
}

#[tokio::test]
async fn an_adl14_source_is_its_opt_with_size_and_digest() {
    let (viewer, session) = signed_in().await.expect("the viewer serves");
    let page = viewer
        .app
        .get("/templates/Example%20vital%20signs.v1/source")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    let opt = fixture("template.opt").expect("a fixture");
    page.assert_inertia()
        .equals("template.tab", "source")
        .equals("template.source.value.format", "opt")
        .equals("template.source.value.text", &opt)
        .equals("template.source.value.bytes", opt.len())
        .equals("template.nodes", serde_json::Value::Null);
}

#[tokio::test]
async fn an_adl14_source_converts_to_adl2_root_by_root() {
    let (viewer, session) = signed_in().await.expect("the viewer serves");
    let page = viewer
        .app
        .get("/templates/Example%20vital%20signs.v1/source?format=adl2")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("template.source.value.format", "adl2")
        .equals(
            "template.source.value.text",
            "archetype (adl_version=2.4; rm_release=1.1.0; generated)\n    openEHR-EHR-COMPOSITION.encounter.v1.0.0\n\narchetype (adl_version=2.4; rm_release=1.1.0; generated)\n    openEHR-EHR-OBSERVATION.blood_pressure.v2.0.0\n",
        );
}

#[tokio::test]
async fn an_adl2_template_shows_its_source_and_no_web_template() {
    let (viewer, session) = signed_in().await.expect("the viewer serves");
    let tree = viewer
        .app
        .get("/templates/openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0")
        .cookie(SESSION_COOKIE, &session)
        .await;
    tree.assert_ok();
    tree.assert_inertia()
        .equals("template.header.value.adl", "2")
        .equals("template.nodes", serde_json::Value::Null);
    let source = viewer
        .app
        .get("/templates/openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0/source")
        .cookie(SESSION_COOKIE, &session)
        .await;
    source.assert_ok();
    source
        .assert_inertia()
        .equals("template.source.value.format", "adl2")
        .equals(
            "template.source.value.text",
            fixture("template.adlt").expect("a fixture"),
        );
}

#[tokio::test]
async fn a_template_the_cdr_does_not_hold_is_not_found() {
    let (viewer, session) = signed_in().await.expect("the viewer serves");
    viewer
        .app
        .get("/templates/No%20such%20template.v1")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
    viewer
        .app
        .get("/templates/No%20such%20template.v1/download")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_refused_web_template_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(VITALS))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    viewer.serve_fixtures().await.expect("the fixtures");
    let page = viewer
        .app
        .get("/templates/Example%20vital%20signs.v1")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("template.header.state", "read")
        .equals("template.header.value.archetypes", serde_json::Value::Null)
        .equals("template.nodes.state", "failed")
        .equals("template.nodes.failure.status", 403);
}

#[tokio::test]
async fn the_download_serves_the_opt_as_a_file() {
    let (viewer, session) = signed_in().await.expect("the viewer serves");
    let file = viewer
        .app
        .get("/templates/Example%20vital%20signs.v1/download")
        .cookie(SESSION_COOKIE, &session)
        .await;
    file.assert_ok()
        .assert_header("content-type", "application/xml")
        .assert_header(
            "content-disposition",
            "attachment; filename=\"Example_vital_signs.v1.opt\"",
        );
    assert_eq!(file.text(), fixture("template.opt").expect("a fixture"));
}

#[tokio::test]
async fn the_example_serves_the_cdrs_composition_as_a_file() {
    let (viewer, session) = signed_in().await.expect("the viewer serves");
    serve(
        &viewer,
        &format!("{VITALS}/example"),
        "application/json",
        "template-example.json",
        "application/json",
    )
    .await
    .expect("the example mounts");
    let file = viewer
        .app
        .get("/templates/Example%20vital%20signs.v1/example")
        .cookie(SESSION_COOKIE, &session)
        .await;
    file.assert_ok()
        .assert_header("content-type", "application/json")
        .assert_header(
            "content-disposition",
            "attachment; filename=\"Example_vital_signs.v1.example.json\"",
        );
    assert_eq!(
        file.text(),
        fixture("template-example.json").expect("a fixture")
    );
}

#[tokio::test]
async fn an_example_the_cdr_refuses_is_no_file() {
    let (viewer, session) = signed_in().await.expect("the viewer serves");
    Mock::given(method("GET"))
        .and(path(format!("{PROBLEMS}/example")))
        .respond_with(ResponseTemplate::new(422))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get("/templates/openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0/example")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(502);
}

#[tokio::test]
async fn a_delete_removes_the_template_through_the_admin_api() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .and(path(ADMIN_VITALS))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete("/templates/Example%20vital%20signs.v1")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/templates");
}

/// Asserts that a delete the CDR answers with `status` comes back with `code`.
async fn assert_delete_refused(status: u16, code: &str) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("DELETE"))
        .and(path(ADMIN_VITALS))
        .respond_with(ResponseTemplate::new(status))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .delete("/templates/Example%20vital%20signs.v1")
        .header(
            "referer",
            "http://localhost/templates/Example%20vital%20signs.v1",
        )
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", code)]);
}

#[tokio::test]
async fn a_template_in_use_is_not_deleted() {
    assert_delete_refused(409, "refused:409").await;
}

#[tokio::test]
async fn a_delete_without_the_admin_role_is_refused() {
    assert_delete_refused(403, "forbidden:403").await;
}
