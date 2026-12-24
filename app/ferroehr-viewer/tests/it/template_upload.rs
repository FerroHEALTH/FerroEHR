// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template upload over a `wiremock` CDR: the archetypes it stores, and
//! one operational template posted to the Definition API with its release's
//! media type (ITS-REST 1.1.0, `POST /definition/template/{adl}`).

use app::http::handlers::upload::LIMIT;
use laravel::http::client::Attachment;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_string, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// Where the CDR stores an ADL 1.4 template.
const ADL14: &str = "/ferroehr/rest/openehr/v1/definition/template/adl1.4";

/// Where the CDR stores an ADL 2 template.
const ADL2: &str = "/ferroehr/rest/openehr/v1/definition/template/adl2";

/// Answers an upload to `at` with `status` and `body`.
async fn stores(viewer: &Viewer, at: &str, status: u16, body: &str) {
    Mock::given(method("POST"))
        .and(path(at))
        .respond_with(ResponseTemplate::new(status).set_body_raw(body, "application/json"))
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_upload_form_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/templates/upload")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_form_carries_the_archetypes_of_both_releases_sorted() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for (release, ids) in [
        ("adl1.4", r#"["openEHR-EHR-OBSERVATION.pulse.v2"]"#),
        (
            "adl2",
            r#"["openEHR-EHR-CLUSTER.anatomical_location.v1.0.0"]"#,
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(format!(
                "/ferroehr/rest/extensions/v1/definition/archetype/{release}"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_raw(ids, "application/json"))
            .mount(&viewer.cdr)
            .await;
    }
    let page = viewer
        .app
        .get("/templates/upload")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia().component("TemplateUpload").equals(
        "held.value",
        [
            "openEHR-EHR-CLUSTER.anatomical_location.v1.0.0",
            "openEHR-EHR-OBSERVATION.pulse.v2",
        ],
    );
}

#[tokio::test]
async fn a_refused_archetype_list_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/templates/upload")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("held.state", "failed")
        .equals("held.failure.status", 403);
}

#[tokio::test]
async fn an_opt_is_uploaded_as_xml_and_opens_its_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let opt = fixture("template.opt").expect("a fixture");
    Mock::given(method("POST"))
        .and(path(ADL14))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("content-type", "application/xml"))
        .and(header("prefer", "return=identifier"))
        .and(body_string(opt.clone()))
        .respond_with(ResponseTemplate::new(201).set_body_raw(
            r#"{"template_id":"Example vital signs.v1"}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/templates/upload")
        .header("referer", "http://localhost/templates/upload")
        .form([("adl", "1.4")])
        .attach("file", Attachment::from_data(opt, "vital-signs.opt"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/templates/Example%20vital%20signs.v1");
}

#[tokio::test]
async fn an_adl2_template_is_uploaded_as_text() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let source = fixture("template.adlt").expect("a fixture");
    Mock::given(method("POST"))
        .and(path(ADL2))
        .and(header("content-type", "text/plain"))
        .and(body_string(source.clone()))
        .respond_with(ResponseTemplate::new(201).set_body_raw(
            r#"{"template_id":"openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0"}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/templates/upload")
        .header("referer", "http://localhost/templates/upload")
        .form([("adl", "2")])
        .attach("file", Attachment::from_data(source, "problems.adlt"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/templates/openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0");
}

#[tokio::test]
async fn an_unknown_release_is_refused_before_the_cdr_is_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/templates/upload")
        .header("referer", "http://localhost/templates/upload")
        .form([("adl", "1.5")])
        .attach("file", Attachment::from_data("<template/>", "t.opt"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("adl", "adl")]);
}

#[tokio::test]
async fn a_held_id_is_drawn_on_the_file() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    stores(&viewer, ADL14, 409, "{}").await;
    viewer
        .app
        .post("/templates/upload")
        .header("referer", "http://localhost/templates/upload")
        .form([("adl", "1.4")])
        .attach("file", Attachment::from_data("<template/>", "t.opt"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("file", "held")]);
}

#[tokio::test]
async fn a_refused_file_is_drawn_on_the_file() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    stores(&viewer, ADL14, 422, "{}").await;
    viewer
        .app
        .post("/templates/upload")
        .header("referer", "http://localhost/templates/upload")
        .form([("adl", "1.4")])
        .attach("file", Attachment::from_data("<template/>", "t.opt"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("file", "refused")]);
}

#[tokio::test]
async fn any_other_failure_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    stores(&viewer, ADL2, 403, "{}").await;
    viewer
        .app
        .post("/templates/upload")
        .header("referer", "http://localhost/templates/upload")
        .form([("adl", "2")])
        .attach(
            "file",
            Attachment::from_data("operational_template", "t.adlt"),
        )
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn a_file_the_cdr_finds_too_large_is_drawn_on_the_file() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    stores(&viewer, ADL14, 413, "{}").await;
    viewer
        .app
        .post("/templates/upload")
        .header("referer", "http://localhost/templates/upload")
        .form([("adl", "1.4")])
        .attach("file", Attachment::from_data("<template/>", "t.opt"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("file", "tooLargeCdr")]);
}

#[tokio::test]
async fn a_file_over_the_viewers_limit_is_refused_before_the_cdr_is_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let over = usize::try_from(LIMIT + 1).expect("a size of this machine");
    viewer
        .app
        .post("/templates/upload")
        .header("referer", "http://localhost/templates/upload")
        .form([("adl", "1.4")])
        .attach("file", Attachment::from_data(vec![b' '; over], "t.opt"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("file", "tooLarge")]);
}

#[tokio::test]
async fn a_refused_template_carries_what_the_cdr_said() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    stores(
        &viewer,
        ADL14,
        400,
        r#"{"status":400,"detail":"the payload is no operational template"}"#,
    )
    .await;
    viewer
        .app
        .post("/templates/upload")
        .header("referer", "http://localhost/templates/upload")
        .form([("adl", "1.4")])
        .attach("file", Attachment::from_data("a letter", "t.opt"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[
            ("file", "refused"),
            ("reason", "the payload is no operational template"),
        ]);
}
