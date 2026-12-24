// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A write whose answer was lost, over a `wiremock` CDR: the first attempt
//! commits and answers `500`, and the client's repeat is refused because the
//! version it names is no longer the latest. The page says that it is saved
//! only when the CDR holds the user's own commit with the content they sent.

#![expect(
    clippy::disallowed_types,
    reason = "the CDR's answers are built from the canonical JSON fixtures"
)]

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use openehr_its::json::{from_canonical_json, to_canonical_value};
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use openehr_term::codes::VersionLifecycleState;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The status version the sheet was drawn from, and the one after it.
const REPLACED: &str = "8849182c-82ad-4088-a07f-48ead4180515::example.cdr::3";
const COMMITTED: &str = "8849182c-82ad-4088-a07f-48ead4180515::example.cdr::4";

/// The listed care relationship, its current version and the one after it.
const RELATIONSHIP: &str = "1e5f2a96-3b7c-4d8e-9f01-a2b3c4d5e6f7";
const LISTED: &str = "1e5f2a96-3b7c-4d8e-9f01-a2b3c4d5e6f7::example.cdr::1";
const REMOVED: &str = "1e5f2a96-3b7c-4d8e-9f01-a2b3c4d5e6f7::example.cdr::2";

/// The `sub` the test provider signs the user in with.
pub(crate) const USER: &str = "synthetic-user";

/// The fixture `name` as JSON.
pub(crate) fn document(name: &str) -> Value {
    serde_json::from_slice(fixture(name).expect("a fixture").as_ref()).expect("JSON")
}

/// `history` with the version `version` after its newest, a change of type
/// `change` for `reason` that the login `subject` of `issuer` committed.
fn followed(
    mut history: Value,
    version: &str,
    (change, reason): (&str, Option<&str>),
    (issuer, subject): (&str, &str),
) -> Value {
    let mut item = history["items"][0].clone();
    item["version_id"]["value"] = json!(version);
    item["audits"][0]["change_type"]["defining_code"]["code_string"] = json!(change);
    if let Some(reason) = reason {
        item["audits"][0]["description"] = json!({"_type": "DV_TEXT", "value": reason});
    }
    item["audits"][0]["committer"] = json!({
        "_type": "PARTY_IDENTIFIED",
        "name": "Sam Example",
        "identifiers": [{
            "_type": "DV_IDENTIFIER", "issuer": issuer, "id": subject, "type": "oauth2"
        }]
    });
    history["items"]
        .as_array_mut()
        .expect("the items")
        .push(item);
    history
}

/// A history of the version `replaced` and the version `next` after it, as
/// [`followed`] writes that one.
pub(crate) fn succession(
    replaced: &str,
    next: &str,
    audit: (&str, Option<&str>),
    login: (&str, &str),
) -> Value {
    let mut history = document("ehr-status-history.json");
    let mut first = history["items"][0].take();
    first["version_id"]["value"] = json!(replaced);
    history["items"] = json!([first]);
    followed(history, next, audit, login)
}

/// The status [`save`] commits, as its version holds it.
fn committed() -> Value {
    let mut status: EhrStatus =
        from_canonical_json(&fixture("ehr-status.json").expect("a fixture")).expect("a status");
    status.is_modifiable = false;
    let mut status = to_canonical_value(&status);
    status["uid"]["value"] = json!(COMMITTED);
    status
}

/// Mounts `body` as the answer to the `GET` of `at`.
pub(crate) async fn serve(viewer: &Viewer, at: &str, body: &Value) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&viewer.cdr)
        .await;
}

/// Mounts a write of `at` by `verb` that commits without its answer, a `500`,
/// and is refused with `status` when it comes again.
pub(crate) async fn lose_the_answer(viewer: &Viewer, verb: &str, at: &str, status: u16) {
    Mock::given(method(verb))
        .and(path(at))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(1)
        .with_priority(1)
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method(verb))
        .and(path(at))
        .respond_with(ResponseTemplate::new(status))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

/// The answer to a save that switches updates off, from a sheet at another
/// address than the page a save opens, over a CDR that loses the first answer,
/// refuses the repeat with `status`, and then holds `held`, committed by the
/// login `subject`, in the state `state`.
async fn save_over(
    status: u16,
    subject: &str,
    held: &Value,
    state: VersionLifecycleState,
) -> TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    let at = format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status");
    serve(&viewer, &at, held).await;
    let replaced = document("ehr-status.json");
    for (version, state, holds) in [
        (REPLACED, VersionLifecycleState::Complete, &replaced),
        (COMMITTED, state, held),
    ] {
        let at =
            format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_ehr_status/version/{version}");
        viewer.serve_version(&at, state, holds).await;
    }
    let history = followed(
        document("ehr-status-history.json"),
        COMMITTED,
        ("251", Some("Closed after the merge")),
        (&viewer.provider.uri(), subject),
    );
    let versions =
        format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_ehr_status/revision_history");
    serve(&viewer, &versions, &history).await;
    lose_the_answer(&viewer, "PUT", &at, status).await;
    viewer
        .app
        .put(format!("/patients/{EHR}/status"))
        .header("referer", "http://localhost/patients")
        .form([
            ("version", REPLACED),
            ("queryable", "1"),
            ("namespace", "example.mrn"),
            ("reason", "Closed after the merge"),
        ])
        .cookie(SESSION_COOKIE, &session)
        .await
}

/// [`save_over`] with the version it holds complete, as the user saves it.
async fn save(status: u16, subject: &str, held: &Value) -> TestResponse {
    save_over(status, subject, held, VersionLifecycleState::Complete).await
}

#[tokio::test]
async fn a_save_whose_answer_was_lost_is_saved() {
    for status in [409, 412] {
        save(status, USER, &committed())
            .await
            .assert_redirect_to(format!("/patients/{EHR}/status"));
    }
}

#[tokio::test]
async fn the_same_content_from_someone_else_is_not_the_users_save() {
    save(412, "another-user", &committed())
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

#[tokio::test]
async fn other_content_from_the_same_user_is_not_this_save() {
    let mut held = committed();
    held["is_queryable"] = json!(false);
    save(412, USER, &held)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

/// A draft and a finished version of one text are two saves, so the page does
/// not call the one saved when the CDR holds the other.
#[tokio::test]
async fn the_same_content_in_another_state_is_not_this_save() {
    save_over(412, USER, &committed(), VersionLifecycleState::Incomplete)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

#[tokio::test]
async fn content_of_a_later_version_is_not_this_save() {
    let mut held = committed();
    held["uid"]["value"] = json!("8849182c-82ad-4088-a07f-48ead4180515::example.cdr::5");
    save(412, USER, &held)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

/// A viewer whose CDR lists `listed` for the record's subject and shows a
/// change of type `change` by the login `subject` as the newest version of the
/// care relationship, and the session of a signed-in user.
async fn caring(listed: &Value, change: &str, subject: &str) -> (Viewer, String) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    let extensions = "/ferroehr/rest/extensions/v1";
    let status = format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status");
    serve(&viewer, &status, &document("ehr-status.json")).await;
    serve(&viewer, &format!("{extensions}/care_relationship"), listed).await;
    let history = followed(
        document("care-relationship-history.json"),
        REMOVED,
        (change, None),
        (&viewer.provider.uri(), subject),
    );
    let versions =
        format!("{extensions}/versioned_care_relationship/{RELATIONSHIP}/revision_history");
    serve(&viewer, &versions, &history).await;
    (viewer, session)
}

/// Asks for the removal of the care relationship.
async fn removal(viewer: &Viewer, session: &str) -> TestResponse {
    let page = format!("/patients/{EHR}/care/{RELATIONSHIP}");
    viewer
        .app
        .delete(&page)
        .header("referer", format!("http://localhost{page}"))
        .form([("version", LISTED)])
        .cookie(SESSION_COOKIE, session)
        .await
}

/// The answer to a removal of the listed care relationship over a CDR that
/// loses the first answer, refuses the repeat with `status`, and then shows a
/// change of type `change` by the user as the newest version.
async fn remove(status: u16, change: &str) -> TestResponse {
    let (viewer, session) = caring(&document("care-relationships.json"), change, USER).await;
    let at = format!("/ferroehr/rest/extensions/v1/care_relationship/{RELATIONSHIP}");
    lose_the_answer(&viewer, "DELETE", &at, status).await;
    removal(&viewer, &session).await
}

/// The list of the subject no longer holds a relationship that is removed.
#[tokio::test]
async fn a_removal_asked_again_after_both_answers_were_lost_is_removed() {
    let (viewer, session) = caring(&json!([]), "523", USER).await;
    removal(&viewer, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/care"));
}

#[tokio::test]
async fn a_relationship_someone_else_removed_is_not_found() {
    let (viewer, session) = caring(&json!([]), "523", "another-user").await;
    removal(&viewer, &session).await.assert_not_found();
}

#[tokio::test]
async fn a_removal_whose_answer_was_lost_is_removed() {
    for status in [400, 412] {
        remove(status, "523")
            .await
            .assert_redirect_to(format!("/patients/{EHR}/care"));
    }
}

#[tokio::test]
async fn a_change_is_no_removal() {
    remove(412, "251")
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}
