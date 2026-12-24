// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access log review over a `wiremock` CDR.
//!
//! A page of the access log across the CDR (`GET
//! {extensions}admin/access-log`), each patient read
//! from the patient list by EHR id, the verification of the chain
//! (`POST {extensions}admin/access-log/verify`), the signed checkpoints and
//! the erasure of an entry.

use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_partial_json, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, carried, fixture, role_refusal};

/// The review's route.
const REVIEW: &str = "/ferroehr/rest/extensions/v1/admin/access-log";

/// The verification's route.
const VERIFY: &str = "/ferroehr/rest/extensions/v1/admin/access-log/verify";

/// The EHR every entry of the fixture is about.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The part of a patient list search the stub matches on.
#[derive(serde::Serialize)]
struct Asked {
    ehr_id: &'static str,
}

/// A signed-in viewer over the fixture's page of the review.
async fn signed_in() -> Result<(Viewer, String), Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    viewer.serve_fixtures().await?;
    Mock::given(method("GET"))
        .and(path(REVIEW))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("access-log-review.json")?, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/extensions/v1/admin/patient-list"))
        .and(body_partial_json(Asked { ehr_id: EHR }))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(fixture("record.json")?, "application/json"),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Ok((viewer, session))
}

/// Answers the review with `status`.
async fn refuse(status: u16) -> Result<(Viewer, String), Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    viewer.serve_fixtures().await?;
    Mock::given(method("GET"))
        .and(path(REVIEW))
        .respond_with(ResponseTemplate::new(status))
        .mount(&viewer.cdr)
        .await;
    Ok((viewer, session))
}

#[tokio::test]
async fn the_review_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/access-log")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_review_names_each_patient_and_counts_the_accesses() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/access-log?from=2026-12-12&to=2026-12-18")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/Review")
        .equals("review.filters.from", "2026-12-12")
        .equals("review.listing.value.total", 41)
        .equals("review.listing.value.emergency", 6)
        .equals("review.listing.value.refused", 3)
        .equals("review.listing.value.rows.0.listed.kind", "entry")
        .equals("review.listing.value.rows.0.ehrId", EHR)
        .equals(
            "review.listing.value.rows.0.subject.person.name",
            "Jordan Sample",
        )
        .equals(
            "review.listing.value.rows.0.authorisations.0.code",
            "justification",
        )
        .equals("review.listing.value.rows.3.listed.kind", "tombstone")
        .equals("review.listing.value.rows.3.subject.state", "none")
        .equals("review.verified", serde_json::Value::Null);
    assert!(
        !carried(&page).contains("SYN-000-4821"),
        "the subject identifier never reaches the page"
    );
}

#[tokio::test]
async fn the_filters_reach_the_review_as_its_parameters() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(REVIEW))
        .and(query_param("from", "2026-12-12T00:00:00Z"))
        .and(query_param("to", "2026-12-18T23:59:59.999Z"))
        .and(query_param("outcome", "openehr_access|refused"))
        .and(query_param("justification", "emergency"))
        .and(query_param("offset", "100"))
        .and(query_param("fetch", "50"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"entries":[],"total":0,"counts":{"emergency":0,"refused":0}}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/access-log?from=2026-12-12&to=2026-12-18&refused=true&ground=emergency&page=2&size=50")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("review.listing.state", "read")
        .equals("review.listing.value.total", 0);
}

#[tokio::test]
async fn a_review_without_filters_asks_for_every_outcome_and_ground() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(REVIEW))
        .and(query_param_is_missing("outcome"))
        .and(query_param_is_missing("justification"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"entries":[],"total":0,"counts":{"emergency":0,"refused":0}}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_ok();
}

#[tokio::test]
async fn a_verification_is_drawn_with_the_checkpoint_it_read() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(VERIFY))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"intact":true,"checkpoint":{"sequence":48213,"digest":"00","time_sealed":"2026-12-18T00:00:00Z"},"findings":[],"chain":[],"imported":[]}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/Review")
        .equals("review.verified.value.intact", true)
        .equals("review.verified.value.sealed", "2026-12-18T00:00:00Z")
        .equals("review.listing.value.total", 41);
}

#[tokio::test]
async fn a_verification_the_cdr_fails_is_drawn_as_its_failure() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(VERIFY))
        .respond_with(ResponseTemplate::new(500))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .post("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("review.verified.state", "failed")
        .equals("review.verified.failure.status", 500);
}

#[tokio::test]
async fn a_review_the_cdr_refuses_is_the_no_access_page() {
    let (viewer, session) = refuse(403).await.expect("the user signs in");
    let page = viewer
        .app
        .get("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia().component("Error");
}

#[tokio::test]
async fn a_cdr_without_its_audit_store_is_drawn_as_its_failure() {
    let (viewer, session) = refuse(409).await.expect("the user signs in");
    let page = viewer
        .app
        .get("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("review.listing.state", "failed")
        .equals("review.listing.failure.status", 409);
}

/// The checkpoint's route.
const CHECKPOINT: &str = "/ferroehr/rest/extensions/v1/admin/access-log/checkpoint";

/// The erasure's route.
const ERASE: &str = "/ferroehr/rest/extensions/v1/admin/access-log/erase";

/// The entry the cases erase, the first of the fixture.
const ENTRY: &str = "0193f1a2-7c1e-7b4a-9f00-2c6d1e8b5a01";

/// A checkpoint as the CDR answers it.
const SEALED: &str = r#"{"_type":"ACCESS_LOG_CHECKPOINT","system_id":"cdr.example.org","sequence":48213,"digest":"00","algorithm":"SHA-256","time_sealed":{"_type":"DV_DATE_TIME","value":"2026-12-18T00:00:00Z"},"signer":{"_type":"PARTY_IDENTIFIED","name":"Example Hospital"},"proof":"synthetic-proof"}"#;

/// An erasure as its dialog posts it.
#[derive(Clone, Copy, serde::Serialize)]
struct Erasure {
    uid: &'static str,
    law: &'static str,
    provision: &'static str,
    words: &'static str,
}

/// An erasure on GDPR Art. 17(1)(e).
const ORDERED: Erasure = Erasure {
    uid: ENTRY,
    law: "http://data.europa.eu/eli/reg/2016/679/oj",
    provision: "art_17.par_1.pnt_e",
    words: "Erasure for a legal obligation",
};

/// The erasure the CDR takes, its ground a `DV_CODED_TEXT`.
#[derive(serde::Serialize)]
struct Wanted {
    uid: &'static str,
    grounds: [Ground; 1],
}

/// One ground of an erasure.
#[derive(serde::Serialize)]
struct Ground {
    #[serde(rename = "_type")]
    class: &'static str,
    value: &'static str,
    defining_code: Code,
}

/// The `CODE_PHRASE` of a ground.
#[derive(serde::Serialize)]
struct Code {
    terminology_id: Terminology,
    code_string: &'static str,
}

/// The terminology of a code.
#[derive(serde::Serialize)]
struct Terminology {
    value: &'static str,
}

/// Posts `form` to the act `route` of the filtered review.
async fn act<T: serde::Serialize + ?Sized>(
    viewer: &Viewer,
    session: &str,
    route: &str,
    form: &T,
) -> laravel::testing::TestResponse {
    viewer
        .app
        .post(format!("/access-log/{route}?refused=true&size=50"))
        .header("referer", "http://localhost/access-log")
        .form(form)
        .cookie(SESSION_COOKIE, session)
        .await
}

/// A signed-in viewer whose CDR answers a `POST` to `route` with `status`, `calls` times.
async fn answering(
    route: &str,
    status: u16,
    calls: u64,
) -> Result<(Viewer, String), Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    Mock::given(method("POST"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(status).set_body_raw(SEALED, "application/json"))
        .expect(calls)
        .mount(&viewer.cdr)
        .await;
    Ok((viewer, session))
}

#[tokio::test]
async fn the_review_names_the_newest_checkpoint_with_its_time() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(CHECKPOINT))
        .respond_with(ResponseTemplate::new(200).set_body_raw(SEALED, "application/json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("review.checkpoint.value.sequence", 48213)
        .equals("review.checkpoint.value.sealed", "2026-12-18T00:00:00Z");
}

#[tokio::test]
async fn a_log_without_a_checkpoint_is_said_to_have_none() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(CHECKPOINT))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("review.checkpoint.state", "read")
        .equals("review.checkpoint.value", serde_json::Value::Null);
}

#[tokio::test]
async fn a_signed_checkpoint_returns_to_the_same_review() {
    let (viewer, session) = answering(CHECKPOINT, 200, 1)
        .await
        .expect("the user signs in");
    act(&viewer, &session, "checkpoint", &())
        .await
        .assert_redirect_to("/access-log?refused=true&size=50");
}

#[tokio::test]
async fn a_checkpoint_the_cdr_refuses_comes_back_with_its_status() {
    for (status, code) in [(403, "forbidden:403"), (409, "refused:409")] {
        let (viewer, session) = answering(CHECKPOINT, status, 1)
            .await
            .expect("the user signs in");
        act(&viewer, &session, "checkpoint", &())
            .await
            .assert_invalid_messages(&[("checkpoint", code)]);
    }
}

#[tokio::test]
async fn an_erasure_names_the_entry_and_the_provision_that_orders_it() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let wanted = Wanted {
        uid: ENTRY,
        grounds: [Ground {
            class: "DV_CODED_TEXT",
            value: ORDERED.words,
            defining_code: Code {
                terminology_id: Terminology { value: ORDERED.law },
                code_string: ORDERED.provision,
            },
        }],
    };
    Mock::given(method("POST"))
        .and(path(ERASE))
        .and(body_partial_json(wanted))
        .respond_with(ResponseTemplate::new(200).set_body_raw("{}", "application/json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    act(&viewer, &session, "erase", &ORDERED)
        .await
        .assert_redirect_to("/access-log?refused=true&size=50");
}

#[tokio::test]
async fn an_erasure_without_a_ground_never_reaches_the_cdr() {
    let (viewer, session) = answering(ERASE, 200, 0).await.expect("the user signs in");
    for (form, field) in [
        (Erasure { uid: "", ..ORDERED }, "uid"),
        (Erasure { law: "", ..ORDERED }, "law"),
        (
            Erasure {
                law: "the GDPR",
                ..ORDERED
            },
            "law",
        ),
        (
            Erasure {
                provision: " ",
                ..ORDERED
            },
            "provision",
        ),
        (
            Erasure {
                words: " ",
                ..ORDERED
            },
            "words",
        ),
    ] {
        act(&viewer, &session, "erase", &form)
            .await
            .assert_invalid_messages(&[(field, field)]);
    }
}

#[tokio::test]
async fn an_erasure_the_cdr_refuses_comes_back_with_its_status() {
    for (status, code) in [
        (403, "forbidden:403"),
        (404, "refused:404"),
        (409, "refused:409"),
    ] {
        let (viewer, session) = answering(ERASE, status, 1)
            .await
            .expect("the user signs in");
        act(&viewer, &session, "erase", &ORDERED)
            .await
            .assert_invalid_messages(&[("cdr", code)]);
    }
}

#[tokio::test]
async fn neither_act_is_open_to_a_visitor() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    for route in ["/access-log/checkpoint", "/access-log/erase"] {
        viewer.app.post(route).await.assert_redirect_to("/sign-in");
    }
}

#[tokio::test]
async fn a_review_that_needs_a_role_names_it_and_the_users_own() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    Mock::given(method("GET"))
        .and(path(REVIEW))
        .respond_with(role_refusal("Beheerder", r#"["CLINICIAN"]"#))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia()
        .component("Error")
        .equals("error.status", 403)
        .equals("needed.role", "Beheerder")
        .equals("needed.held.0", "CLINICIAN");
}
