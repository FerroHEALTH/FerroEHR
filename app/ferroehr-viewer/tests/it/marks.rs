// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's legal marks over a `wiremock` CDR: the page reads the
//! restriction register, the objection, the access delays and the retention
//! facts from FerroEHR's admin extensions, and each write posts its body to
//! the extension that records it.

use app::cdr::marks::COMPOSITIONS;
use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{
    body_json, body_partial_json, header, method, path, path_regex, query_param,
};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, STATUS, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The invented versioned composition the access delay holds.
const OBJECT: &str = "2b3c4d5e-1f2a-4b3c-9d4e-5f6a7b8c9d0e";

/// The CDR's admin path of `route`.
fn admin(route: &str) -> String {
    format!("/ferroehr/rest/extensions/v1/admin/{route}")
}

/// The query text of an AQL body.
#[derive(Serialize)]
struct Query<'a> {
    q: &'a str,
}

/// Mounts the record's reads and each register's answer from its fixture.
async fn serve_marks(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(Query { q: COMPOSITIONS }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("marks-compositions.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    for (route, name) in [
        ("restriction", "marks-restrictions.json"),
        ("research-objection", "marks-objection.json"),
        ("access-delay", "marks-delays.json"),
        ("retention/anchor", "marks-anchor.json"),
        ("retention/hold", "marks-holds.json"),
    ] {
        Mock::given(method("GET"))
            .and(path(admin(route)))
            .and(query_param("ehr_id", EHR))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(fixture(name).expect("a fixture"), "application/json"),
            )
            .mount(&viewer.cdr)
            .await;
    }
}

/// Posts `form` to the write `route` of the marks page.
async fn post<T: Serialize + ?Sized>(
    viewer: &Viewer,
    session: &str,
    route: &str,
    form: &T,
) -> laravel::testing::TestResponse {
    viewer
        .app
        .post(format!("/patients/{EHR}/legal-marks/{route}"))
        .header(
            "referer",
            format!("http://localhost/patients/{EHR}/legal-marks"),
        )
        .form(form)
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn the_legal_marks_are_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/legal-marks"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_draws_the_four_marks_with_each_object_by_name() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_marks(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/legal-marks"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/LegalMarks")
        .has_count("restrictions.value", 3)
        .equals("restrictions.value.0.ground", "gdpr-18-1-a")
        .equals("restrictions.value.0.covers.kind", "object")
        .equals("restrictions.value.0.covers.name", "Admission note")
        .equals(
            "restrictions.value.0.covers.uid",
            "4d5e6f7a-3b4c-4d5e-9f0a-1b2c3d4e5f6a::example.cdr::1",
        )
        .equals("restrictions.value.0.covers.start", "2026-12-16T19:32:00Z")
        .equals("restrictions.value.1.covers.kind", "whole")
        .equals("restrictions.value.1.lifted", "2025-04-09T14:30:00Z")
        .equals("objection.value.stands", true)
        .equals("objection.value.objected", "2026-12-02T11:05:00Z")
        .equals("delays.value.0.covers.name", "Laboratory results")
        .equals("delays.value.0.basis", "professional")
        .equals("delays.value.0.held", "2026-12-18T09:55:00Z")
        .equals("delays.value.0.ends", "2026-12-22T00:00:00Z")
        .equals("retention.value.jurisdiction", "NL")
        .equals("retention.value.objectsHeld", 1)
        .has_count("compositions.value.rows", 3)
        .equals("compositions.value.capped", false)
        .equals("compositions.value.rows.0.voId", OBJECT)
        .equals("restrictions.value.0.noted", true)
        .equals("restrictions.value.1.noted", false);
    page.assert_dont_see("Invented note for the test");
}

#[tokio::test]
async fn a_register_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(admin("restriction")))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(admin("research-objection")))
        .respond_with(ResponseTemplate::new(405))
        .mount(&viewer.cdr)
        .await;
    serve_marks(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/legal-marks"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("restrictions.state", "failed")
        .equals("restrictions.failure.kind", "forbidden")
        .equals("restrictions.failure.status", 403)
        .equals("objection.state", "failed")
        .equals("objection.failure.status", 405)
        .equals("delays.state", "read")
        .equals("retention.state", "read");
}

#[tokio::test]
async fn a_failed_composition_list_is_drawn_with_its_status_and_leaves_the_marks_unnamed() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(Query { q: COMPOSITIONS }))
        .respond_with(ResponseTemplate::new(400))
        .mount(&viewer.cdr)
        .await;
    serve_marks(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/legal-marks"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("restrictions.value.0.covers.kind", "object")
        .equals("restrictions.value.0.covers.name", serde_json::Value::Null)
        .equals("compositions.state", "failed")
        .equals("compositions.failure.status", 400);
}

/// A restriction as its dialog posts it.
#[derive(Serialize)]
struct Placed<'a> {
    ground: &'a str,
    covers: &'a str,
    note: &'a str,
}

/// A restriction as the CDR's register takes it.
#[derive(Serialize)]
struct Restricted<'a> {
    ehr_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    vo_id: Option<&'a str>,
    ground: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'a str>,
}

#[tokio::test]
async fn a_restriction_of_one_composition_is_placed() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("restriction")))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(Restricted {
            ehr_id: EHR,
            vo_id: Some(OBJECT),
            ground: "gdpr-18-1-a",
            note: Some("Accuracy contested at the desk"),
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let placed = Placed {
        ground: "gdpr-18-1-a",
        covers: OBJECT,
        note: " Accuracy contested at the desk ",
    };
    post(&viewer, &session, "restriction", &placed)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
}

#[tokio::test]
async fn a_restriction_of_the_whole_record_names_no_object() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("restriction")))
        .and(body_json(Restricted {
            ehr_id: EHR,
            vo_id: None,
            ground: "national",
            note: None,
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let placed = Placed {
        ground: "national",
        covers: "",
        note: "",
    };
    post(&viewer, &session, "restriction", &placed)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
}

#[tokio::test]
async fn a_ground_outside_the_five_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("restriction")))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    for ground in ["", "gdpr-18-1-e", "GDPR-18-1-A"] {
        let placed = Placed {
            ground,
            covers: "",
            note: "",
        };
        post(&viewer, &session, "restriction", &placed)
            .await
            .assert_invalid_messages(&[("ground", "ground")]);
    }
}

#[tokio::test]
async fn a_restriction_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("restriction")))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let placed = Placed {
        ground: "gdpr-18-1-c",
        covers: OBJECT,
        note: "",
    };
    post(&viewer, &session, "restriction", &placed)
        .await
        .assert_invalid_messages(&[("cdr", "refused:404")]);
}

/// The grain a lift or a release posts.
#[derive(Serialize)]
struct Covers<'a> {
    covers: &'a str,
}

/// The grain the CDR takes.
#[derive(Serialize)]
struct Grain<'a> {
    ehr_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    vo_id: Option<&'a str>,
}

#[tokio::test]
async fn a_lift_of_the_whole_record_names_no_object() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("restriction/lift")))
        .and(body_json(Grain {
            ehr_id: EHR,
            vo_id: None,
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    post(
        &viewer,
        &session,
        "restriction/lift",
        &Covers { covers: "" },
    )
    .await
    .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
}

#[tokio::test]
async fn a_lift_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("restriction/lift")))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    post(
        &viewer,
        &session,
        "restriction/lift",
        &Covers { covers: OBJECT },
    )
    .await
    .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

/// The objection the CDR takes.
#[derive(Serialize)]
struct Objected<'a> {
    ehr_id: &'a str,
    objected: bool,
}

#[tokio::test]
async fn an_objection_is_recorded() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("research-objection")))
        .and(body_json(Objected {
            ehr_id: EHR,
            objected: true,
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    post(&viewer, &session, "objection", &Covers { covers: "" })
        .await
        .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
}

#[tokio::test]
async fn an_objection_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("research-objection")))
        .respond_with(ResponseTemplate::new(405))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    post(&viewer, &session, "objection", &Covers { covers: "" })
        .await
        .assert_invalid_messages(&[("cdr", "refused:405")]);
}

#[tokio::test]
async fn a_release_names_the_held_composition() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("access-delay/release")))
        .and(body_json(Grain {
            ehr_id: EHR,
            vo_id: Some(OBJECT),
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    post(&viewer, &session, "release", &Covers { covers: OBJECT })
        .await
        .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
}

#[tokio::test]
async fn a_release_without_a_composition_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("access-delay/release")))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    post(&viewer, &session, "release", &Covers { covers: "" })
        .await
        .assert_invalid_messages(&[("covers", "covers")]);
}

/// A hold as its dialog posts it.
#[derive(Serialize)]
struct Posted<'a> {
    composition: &'a str,
    basis: &'a str,
    until: &'a str,
}

/// A hold as the CDR's register takes it.
#[derive(Serialize)]
struct Held<'a> {
    ehr_id: &'a str,
    vo_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    until: Option<&'a str>,
    note: &'a str,
}

#[tokio::test]
async fn a_hold_ends_when_its_last_day_ends_in_the_site_time_zone() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("access-delay")))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(Held {
            ehr_id: EHR,
            vo_id: OBJECT,
            until: Some("2026-12-22T00:00:00Z"),
            note: "Result to be discussed in person",
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let posted = Posted {
        composition: OBJECT,
        basis: "  Result to be discussed in person ",
        until: "2026-12-21",
    };
    post(&viewer, &session, "hold", &posted)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
}

#[tokio::test]
async fn a_hold_without_a_last_day_leaves_the_end_to_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("access-delay")))
        .and(body_json(Held {
            ehr_id: EHR,
            vo_id: OBJECT,
            until: None,
            note: "Result to be discussed in person",
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let posted = Posted {
        composition: OBJECT,
        basis: "Result to be discussed in person",
        until: "",
    };
    post(&viewer, &session, "hold", &posted)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/legal-marks"));
}

#[tokio::test]
async fn a_hold_without_a_basis_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("access-delay")))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    for basis in ["", "   "] {
        let posted = Posted {
            composition: OBJECT,
            basis,
            until: "",
        };
        post(&viewer, &session, "hold", &posted)
            .await
            .assert_invalid_messages(&[("basis", "basis")]);
    }
}

#[tokio::test]
async fn a_hold_without_a_composition_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("access-delay")))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let posted = Posted {
        composition: "",
        basis: "Result to be discussed in person",
        until: "",
    };
    post(&viewer, &session, "hold", &posted)
        .await
        .assert_invalid_messages(&[("composition", "composition")]);
}

#[tokio::test]
async fn a_hold_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(admin("access-delay")))
        .respond_with(ResponseTemplate::new(400))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let posted = Posted {
        composition: OBJECT,
        basis: "Result to be discussed in person",
        until: "2027-03-01",
    };
    post(&viewer, &session, "hold", &posted)
        .await
        .assert_invalid_messages(&[("cdr", "refused:400")]);
}

/// Refuses whom the record is about, as the CDR does of one under a restriction
/// of processing.
async fn serve_unnamed(viewer: &Viewer) {
    Mock::given(method("GET"))
        .and(path_regex(STATUS))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
}

/// GDPR Art. 18(3): an administrator lifts a record's restriction on this
/// page, so it opens although the CDR names nobody.
#[tokio::test]
async fn a_restricted_record_opens_its_marks_without_its_card() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_unnamed(&viewer).await;
    serve_marks(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/legal-marks"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/LegalMarks")
        .equals("record", ())
        .has_count("restrictions.value", 3);
}

/// A record the CDR holds for no answer of the user's is not found, as an id
/// no EHR has.
#[tokio::test]
async fn an_absent_record_is_not_found_without_its_registers() {
    for status in [403, 404] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        for route in [
            "restriction",
            "research-objection",
            "access-delay",
            "retention/anchor",
            "retention/hold",
        ] {
            Mock::given(method("GET"))
                .and(path(admin(route)))
                .respond_with(ResponseTemplate::new(status))
                .mount(&viewer.cdr)
                .await;
        }
        Mock::given(method("GET"))
            .and(path_regex(STATUS))
            .respond_with(ResponseTemplate::new(404))
            .with_priority(1)
            .mount(&viewer.cdr)
            .await;
        viewer
            .app
            .get(format!("/patients/{EHR}/legal-marks"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_not_found();
    }
}

/// A lift that does not say what it covers is refused; an empty one covers the
/// whole record (#8309).
#[tokio::test]
async fn a_lift_that_leaves_what_it_covers_out_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let nothing: [(&str, &str); 0] = [];
    post(&viewer, &session, "restriction/lift", &nothing)
        .await
        .assert_invalid_messages(&[("covers", "covers")]);
}
