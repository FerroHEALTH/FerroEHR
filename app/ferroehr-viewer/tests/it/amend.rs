// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A composition edited as a new version over a `wiremock` CDR: the form of
//! its template is filled from the version's FLAT document, and a save is a
//! `PUT` of the changed document with `If-Match` the version it replaces
//! and the change type and reason in `openehr-audit-details` (ITS-REST 1.1.0
//! EHR API).
//!
//! The version is the invented `composition-version-1.json`, of the template
//! `example.vital_signs.v2`, which the CDR answers with the CKM vital signs
//! OPT of the corpus.

use std::collections::BTreeMap;

use app::cdr::compose::{FlatDocument, FlatValue};
use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_json, header, headers, method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

use crate::compose::{TEMPERATURE, UNIT, vital_signs};
use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The invented versioned composition.
const OBJECT: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f";

/// The version edited.
const VERSION: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1";

/// The version the CDR gives the save.
const SAVED: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::2";

/// The template of the invented version.
const TEMPLATE: &str = "example.vital_signs.v2";

/// A key of the version that no field of the form writes.
const COMPOSER: &str = "vital_signs2/composer|name";

/// The edit page of the version.
fn edit_page() -> String {
    format!("/patients/{EHR}/compositions/{VERSION}/edit")
}

/// The version as a FLAT document: a temperature of 37.2 Cel and its composer.
fn stored() -> FlatDocument {
    FlatDocument::from([
        (String::from(TEMPERATURE), FlatValue::Decimal(37.2)),
        (String::from(UNIT), FlatValue::Text(String::from("Cel"))),
        (
            String::from(COMPOSER),
            FlatValue::Text(String::from("Synthetic Clinician")),
        ),
    ])
}

/// Mounts the record header, the version, its FLAT document and its template.
async fn serve_version(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_composition/{OBJECT}/version/{VERSION}"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("composition-version-1.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition/{VERSION}"
        )))
        .and(header("accept", "application/openehr.wt.flat+json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(stored()))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/definition/template/adl1.4/{TEMPLATE}"
        )))
        .and(header("accept", "application/xml"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vital_signs(), "application/xml"))
        .mount(&viewer.cdr)
        .await;
}

/// The form as the page posts it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Posted {
    change_type: &'static str,
    reason: &'static str,
    values: BTreeMap<&'static str, &'static str>,
}

/// An amendment of the temperature to 37.9 Cel.
fn posted() -> Posted {
    Posted {
        change_type: "250",
        reason: "Corrected the reading",
        values: BTreeMap::from([(TEMPERATURE, "37.9"), (UNIT, "Cel")]),
    }
}

/// Saves `form` as the signed-in user of `session`.
async fn save(viewer: &Viewer, session: &str, form: &Posted) -> laravel::testing::TestResponse {
    viewer
        .app
        .put(format!("/patients/{EHR}/compositions/{VERSION}"))
        .header("referer", format!("http://localhost{}", edit_page()))
        .json(form)
        .cookie(SESSION_COOKIE, session)
        .await
}

/// Answers every save with `status`.
async fn refuse_saves(viewer: &Viewer, status: u16) {
    Mock::given(method("PUT"))
        .and(path_regex(r"/ehr/[0-9a-f-]+/composition/[0-9a-f-]+$"))
        .respond_with(ResponseTemplate::new(status))
        .mount(&viewer.cdr)
        .await;
}

/// Mounts a save that answers the version `SAVED`, matched on `document`
/// and the audit pair `change`.
async fn expect_save(viewer: &Viewer, document: &FlatDocument, change: &str) {
    Mock::given(method("PUT"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition/{OBJECT}"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("if-match", format!("\"{VERSION}\"").as_str()))
        .and(header("content-type", "application/openehr.wt.flat+json"))
        .and(header("openehr-template-id", TEMPLATE))
        .and(header("prefer", "return=minimal"))
        // NOTE: wiremock splits a header value at its commas, so the two pairs are matched apart.
        .and(headers(
            "openehr-audit-details",
            vec![change, "description.value=\"Corrected the reading\""],
        ))
        .and(body_json(document))
        .respond_with(ResponseTemplate::new(204).insert_header("etag", format!("\"{SAVED}\"")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_edit_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(edit_page())
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_form_is_filled_from_the_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let answer = viewer
        .app
        .get(edit_page())
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer
        .assert_inertia()
        .component("Record/CompositionEdit")
        .equals("version.value.uid", VERSION)
        .equals("version.value.number", 1)
        .equals("version.value.template", TEMPLATE)
        .equals("form.value.groups.0.name", "Body temperature")
        .equals(&format!("filled.value.{TEMPERATURE}"), "37.2")
        .equals(&format!("filled.value.{UNIT}"), "Cel")
        .has_count("filled.value", 2)
        .equals("changeTypes.0", "250")
        .equals("changeTypes.1", "251");
}

#[tokio::test]
async fn a_version_the_cdr_does_not_hold_is_a_404() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path_regex(r"/composition/.+"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get(edit_page())
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn an_amendment_puts_the_changed_document_with_if_match_and_opens_the_new_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let mut expected = stored();
    expected.insert(String::from(TEMPERATURE), FlatValue::Decimal(37.9));
    expect_save(&viewer, &expected, "change_type.code_string=\"250\"").await;
    save(&viewer, &session, &posted())
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
}

#[tokio::test]
async fn a_modification_carries_its_own_change_type() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let mut expected = stored();
    expected.insert(String::from(TEMPERATURE), FlatValue::Decimal(37.9));
    expect_save(&viewer, &expected, "change_type.code_string=\"251\"").await;
    let mut form = posted();
    form.change_type = "251";
    save(&viewer, &session, &form)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
}

#[tokio::test]
async fn a_cleared_field_leaves_the_new_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let mut expected = stored();
    expected.remove(TEMPERATURE);
    expected.remove(UNIT);
    expect_save(&viewer, &expected, "change_type.code_string=\"250\"").await;
    let mut form = posted();
    form.values = BTreeMap::from([(TEMPERATURE, ""), (UNIT, "")]);
    save(&viewer, &session, &form)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
}

#[tokio::test]
async fn a_change_type_the_form_does_not_offer_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    refuse_saves(&viewer, 500).await;
    let mut form = posted();
    form.change_type = "249";
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("changeType", "changeType")]);
}

#[tokio::test]
async fn a_save_without_a_reason_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let mut form = posted();
    form.reason = "";
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("reason", "reason")]);
}

#[tokio::test]
async fn a_reason_no_header_carries_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let mut form = posted();
    form.reason = "Gecorrigeerd na één meting";
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("reason", "reasonText")]);
}

#[tokio::test]
async fn a_newer_version_keeps_the_input_with_its_412() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    refuse_saves(&viewer, 412).await;
    save(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

#[tokio::test]
async fn a_document_the_cdr_cannot_read_keeps_the_input_with_its_400() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    refuse_saves(&viewer, 400).await;
    save(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("cdr", "refused:400")]);
}

#[tokio::test]
async fn a_save_the_cdr_forbids_keeps_the_input_with_its_403() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    refuse_saves(&viewer, 403).await;
    save(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn a_conflicting_save_keeps_the_input_with_its_409() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    refuse_saves(&viewer, 409).await;
    save(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("cdr", "refused:409")]);
}

#[tokio::test]
async fn a_version_the_template_refuses_keeps_the_input_with_its_422() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    refuse_saves(&viewer, 422).await;
    save(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("cdr", "refused:422")]);
}
