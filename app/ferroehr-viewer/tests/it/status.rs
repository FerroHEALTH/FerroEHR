// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's status over a `wiremock` CDR: the page reads the current
//! `EHR_STATUS`, its revision history and the `EHR`, and a save is a `PUT`
//! of the changed status with `If-Match` and the reason in
//! `openehr-audit-details` (ITS-REST 1.1.0 EHR API).

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use openehr_base::v1_3::base_types::identification::generic_id::GenericId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use openehr_term::codes::VersionLifecycleState;
use wiremock::matchers::{body_json, header, headers, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The current version of the invented EHR's status.
const VERSION: &str = "8849182c-82ad-4088-a07f-48ead4180515::example.cdr::3";

/// The status path of the invented EHR at the CDR.
fn status_path() -> String {
    format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status")
}

/// Mounts the reads of the status page, its version complete, and the reads
/// of the record header.
async fn serve_status(viewer: &Viewer) {
    serve_status_in(viewer, VersionLifecycleState::Complete).await;
}

/// [`serve_status`] with the status's version in the lifecycle state `state`.
async fn serve_status_in(viewer: &Viewer, state: VersionLifecycleState) {
    let version =
        format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_ehr_status/version/{VERSION}");
    viewer.serve_version(&version, state, &stored()).await;
    viewer.serve_record().await.expect("the record's reads");
    for (at, name) in [
        (status_path(), "ehr-status.json"),
        (
            format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_ehr_status/revision_history"),
            "ehr-status-history.json",
        ),
        (format!("/ferroehr/rest/openehr/v1/ehr/{EHR}"), "ehr.json"),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(fixture(name).expect("a fixture"), "application/json"),
            )
            .mount(&viewer.cdr)
            .await;
    }
}

/// The sheet's form: both switches on, the namespace kept, no new id.
fn saved(reason: &str) -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("version", VERSION.to_owned()),
        ("queryable", "1".to_owned()),
        ("modifiable", "1".to_owned()),
        ("namespace", "example.mrn".to_owned()),
        ("reason", reason.to_owned()),
    ])
}

/// The invented status as the fixture holds it.
fn stored() -> EhrStatus {
    openehr_its::json::from_canonical_json(&fixture("ehr-status.json").expect("a fixture"))
        .expect("the fixture is an EHR_STATUS")
}

#[tokio::test]
async fn the_status_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/status"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_status_page_reads_the_status_its_versions_and_the_ehr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/status"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Status")
        .equals("status.state", "read")
        .equals("status.value.version", VERSION)
        .equals("status.value.number", 3)
        .equals("status.value.queryable", true)
        .equals("status.value.hasSubject", true)
        .equals("status.value.namespace", "example.mrn")
        .equals("status.value.otherDetails", Option::<String>::None)
        .equals("ehr.value.created", "2019-03-03T08:12:00Z")
        .equals("ehr.value.system", "example.cdr")
        .has_count("revisions.value", 3)
        .equals("revisions.value.0.number", 3)
        .equals(
            "revisions.value.0.commit.description",
            "Queryable set to yes",
        )
        .equals("revisions.value.0.commit.by", "other")
        .equals("revisions.value.2.commit.committer", Option::<String>::None)
        .equals("revisions.value.2.commit.by", "person");
    let body = page.text();
    assert!(
        !body.contains("SYN-000-4821"),
        "the page never carries the whole subject id"
    );
}

#[tokio::test]
async fn a_status_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(status_path()))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    serve_status(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/status"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("status.state", "failed")
        .equals("status.failure.kind", "forbidden")
        .equals("status.failure.status", 403)
        .equals("revisions.state", "read");
}

#[tokio::test]
async fn a_save_puts_the_changed_status_with_if_match_and_the_reason() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    let mut expected = stored();
    expected.is_queryable = true;
    expected.is_modifiable = true;
    Mock::given(method("PUT"))
        .and(path(status_path()))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("if-match", format!("\"{VERSION}\"").as_str()))
        // NOTE: wiremock splits a header value at its commas, so the two pairs are matched apart.
        .and(headers(
            "openehr-audit-details",
            vec![
                "change_type.code_string=\"251\"",
                "description.value=\"Data repair finished\"",
            ],
        ))
        .and(body_json(&expected))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .put(format!("/patients/{EHR}/status"))
        .header("referer", format!("http://localhost/patients/{EHR}/status"))
        .form(saved("Data repair finished"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_redirect_to(format!("/patients/{EHR}/status"));
}

#[tokio::test]
async fn an_incomplete_status_stays_incomplete() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status_in(&viewer, VersionLifecycleState::Incomplete).await;
    Mock::given(method("PUT"))
        .and(path(status_path()))
        .and(header(
            "openehr-version",
            "lifecycle_state.code_string=\"553\"",
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put(format!("/patients/{EHR}/status"))
        .header("referer", format!("http://localhost/patients/{EHR}/status"))
        .form(saved("Data repair finished"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/status"));
}

#[tokio::test]
async fn a_new_subject_id_replaces_the_reference() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    let mut expected = stored();
    if let Some(reference) = expected.subject.external_ref.as_deref_mut() {
        reference.namespace = String::from("example.nhs");
        reference.id = ObjectId::GenericId(GenericId {
            value: String::from("SYN-111-2222"),
            scheme: String::from("example.nhs"),
        });
    }
    Mock::given(method("PUT"))
        .and(path(status_path()))
        .and(body_json(&expected))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let mut form = saved("Merged two numbers");
    form.insert("namespace", "example.nhs".to_owned());
    form.insert("subject", "SYN-111-2222".to_owned());
    viewer
        .app
        .put(format!("/patients/{EHR}/status"))
        .header("referer", format!("http://localhost/patients/{EHR}/status"))
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/status"));
}

#[tokio::test]
async fn a_subject_id_without_a_namespace_is_refused_on_the_sheet() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    let mut form = saved("A new number");
    form.insert("namespace", String::new());
    form.insert("subject", "SYN-111-2222".to_owned());
    viewer
        .app
        .put(format!("/patients/{EHR}/status"))
        .header("referer", format!("http://localhost/patients/{EHR}/status"))
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("subject", "both")]);
}

#[tokio::test]
async fn an_emptied_namespace_is_refused_and_never_saved_as_if_it_were_kept() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    let mut form = saved("No namespace");
    form.insert("namespace", String::new());
    viewer
        .app
        .put(format!("/patients/{EHR}/status"))
        .header("referer", format!("http://localhost/patients/{EHR}/status"))
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("subject", "both")]);
}

#[tokio::test]
async fn a_save_without_a_sendable_reason_is_refused_on_the_sheet() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    for (reason, message) in [
        ("", "reason"),
        ("said \"yes\"", "reasonText"),
        ("geëvalueerd", "reasonText"),
    ] {
        viewer
            .app
            .put(format!("/patients/{EHR}/status"))
            .header("referer", format!("http://localhost/patients/{EHR}/status"))
            .form(saved(reason))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[("reason", message)]);
    }
}

#[tokio::test]
async fn a_newer_version_keeps_the_input_and_says_so() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    Mock::given(method("PUT"))
        .and(path(status_path()))
        .respond_with(ResponseTemplate::new(412))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put(format!("/patients/{EHR}/status"))
        .header("referer", format!("http://localhost/patients/{EHR}/status"))
        .form(saved("Data repair finished"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

#[tokio::test]
async fn a_refused_save_carries_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    Mock::given(method("PUT"))
        .and(path(status_path()))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put(format!("/patients/{EHR}/status"))
        .header("referer", format!("http://localhost/patients/{EHR}/status"))
        .form(saved("Data repair finished"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}
