// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The retention page over a `wiremock` CDR: the register and the due list
//! (`GET extensions/v1/admin/retention/policy` and `/due`), each due EHR's
//! patient read by its EHR id.

use std::collections::BTreeMap;

use app::cdr::retention::{Anchor, NewPeriod};
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_json, method, path, path_regex, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, STATUS, Viewer, fixture, role_refusal};

/// The register.
const REGISTER: &str = "/ferroehr/rest/extensions/v1/admin/retention/policy";

/// The due list.
const DUE: &str = "/ferroehr/rest/extensions/v1/admin/retention/due";

/// Mounts the register and the due list: one due EHR listed, the other not.
async fn serve_retention(viewer: &Viewer) {
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(REGISTER))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("retention-policy.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(DUE))
        .and(query_param("limit", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("retention-due.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    // The CDR shows the user no record behind the second one that is due.
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    viewer
        .serve_people(
            &[
                "e/ehr_id/value matches",
                "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821",
                "a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177",
            ],
            fixture("record.json").expect("a fixture"),
        )
        .await
        .expect("the patients");
}

#[tokio::test]
async fn retention_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/retention")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_lists_the_register_and_names_each_due_patient() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_retention(&viewer).await;
    let page = viewer
        .app
        .get("/retention")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Retention/Index")
        .equals("retention.rules.state", "read")
        .equals("retention.rules.value.0.jurisdiction", "NL")
        .equals("retention.rules.value.0.period", "20 years")
        .equals("retention.rules.value.1.anchor", "majority")
        .equals("retention.rules.value.2.category", "Medical-Imaging")
        .equals(
            "retention.rules.value.3.category",
            "urn:oid:2.999.7.1|occupational_exposure_surveillance",
        )
        .equals("retention.due.state", "read")
        .equals("retention.due.value.more", false)
        .equals("retention.due.value.rows.0.subject.state", "known")
        .equals(
            "retention.due.value.rows.0.subject.person.name",
            "Jordan Sample",
        )
        .equals("retention.due.value.rows.0.objectsDue", 214)
        .equals("retention.due.value.rows.1.subject.state", "unlisted")
        .equals("retention.due.value.rows.1.objectsHeld", 2)
        // Two periods of one record and one kind, told apart by what they are keyed on.
        .equals("retention.due.value.rows.2.kind", "COMPOSITION")
        .equals("retention.due.value.rows.2.category", "Medical-Imaging")
        .equals("retention.due.value.rows.2.origin", Option::<String>::None)
        .equals("retention.due.value.rows.3.category", "Laboratory-Reports")
        .equals("retention.due.value.rows.3.origin", "example.registry");
}

#[tokio::test]
async fn a_register_the_cdr_refuses_is_the_no_access_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    for route in [REGISTER, DUE] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(403))
            .mount(&viewer.cdr)
            .await;
    }
    let page = viewer
        .app
        .get("/retention")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia()
        .component("Error")
        .equals("error.status", 403)
        .missing("needed");
}

#[tokio::test]
async fn a_due_list_the_cdr_cannot_read_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(REGISTER))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("retention-policy.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(DUE))
        .respond_with(ResponseTemplate::new(503))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/retention")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("retention.rules.state", "read")
        .equals("retention.due.state", "failed")
        .equals("retention.due.failure.status", 503);
}

/// The form Add a rule posts.
fn rule(years: &'static str) -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([
        ("jurisdiction", "NL"),
        ("kind", "COMPOSITION"),
        ("category", " Medical-Imaging "),
        ("years", years),
        ("anchor", "last_commit"),
        ("source", "Example hospital imaging policy"),
    ])
}

#[tokio::test]
async fn a_rule_is_declared_as_its_period_and_the_page_comes_back() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("PUT"))
        .and(path(REGISTER))
        .and(body_json(NewPeriod {
            kind: "COMPOSITION".to_owned(),
            jurisdiction: "NL".to_owned(),
            category: Some("Medical-Imaging".to_owned()),
            period: "15 years".to_owned(),
            anchor: Anchor::LastCommit,
            source: "Example hospital imaging policy".to_owned(),
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/retention/rules")
        .header("referer", "http://localhost/retention")
        .form(rule("15"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_redirect_to("/retention");
}

#[tokio::test]
async fn a_period_out_of_its_range_is_refused_before_the_cdr_is_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("PUT"))
        .and(path(REGISTER))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    for years in ["0", "201"] {
        let answer = viewer
            .app
            .post("/retention/rules")
            .header("referer", "http://localhost/retention")
            .form(rule(years))
            .cookie(SESSION_COOKIE, &session)
            .await;
        answer.assert_invalid_messages(&[("years", "years")]);
    }
}

#[tokio::test]
async fn a_kind_outside_the_four_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for kind in ["PARTY", "composition"] {
        let mut form = rule("15");
        form.insert("kind", kind);
        let answer = viewer
            .app
            .post("/retention/rules")
            .header("referer", "http://localhost/retention")
            .form(form)
            .cookie(SESSION_COOKIE, &session)
            .await;
        answer.assert_invalid_messages(&[("kind", "kind")]);
    }
}

#[tokio::test]
async fn a_jurisdiction_out_of_its_form_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let mut form = rule("15");
    form.insert("jurisdiction", "nl");
    let answer = viewer
        .app
        .post("/retention/rules")
        .header("referer", "http://localhost/retention")
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid(&["jurisdiction"]);
}

#[tokio::test]
async fn a_rule_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("PUT"))
        .and(path(REGISTER))
        .respond_with(ResponseTemplate::new(400))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/retention/rules")
        .header("referer", "http://localhost/retention")
        .form(rule("15"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_invalid_messages(&[("cdr", "refused:400")]);
}

#[tokio::test]
async fn a_register_that_needs_a_role_names_it_to_a_user_without_one() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(REGISTER))
        .respond_with(role_refusal("ADMIN", "[]"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/retention")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia()
        .component("Error")
        .equals("needed.role", "ADMIN")
        .has_count("needed.held", 0);
}
