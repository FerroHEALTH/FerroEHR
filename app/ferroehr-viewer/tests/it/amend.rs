// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A composition edited as a new version over a `wiremock` CDR.
//!
//! The form of its template is filled from the version, and a save is a `PUT` of the
//! version's composition in canonical JSON with the changed fields in it,
//! with `If-Match` the version it replaces, its lifecycle state in
//! `openehr-version` and the change type and reason in
//! `openehr-audit-details` (ITS-REST 1.1.0 EHR API).
//!
//! The version is the invented `composition-version-1.json`, of the template
//! `example.vital_signs.v2`, which the CDR answers with the CKM vital signs
//! OPT of the corpus.

#![expect(
    clippy::disallowed_types,
    reason = "the body of a save is compared as canonical JSON, whatever class it holds"
)]

use std::collections::BTreeMap;

use app::preferences::Locale;
use app::views::edited::EditedComposition;
use laravel::testing::MakesHttpRequests as _;
use openehr_its::json::{from_canonical_value, to_canonical_value};
use openehr_rm::prelude::Composition;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_term::codes::VersionLifecycleState;
use serde::Serialize;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, headers, method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

use crate::compose::{TEMPERATURE, TEMPERATURE_ELEMENT, UNIT, not_allowed, vital_signs};
use crate::lost_answer::{USER, lose_the_answer, serve, succession};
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

/// The FLAT key of the version's body weight, "~" 71.5 kg.
const WEIGHT: &str = "vital_signs2/body_weight/any_event:0/weight";

/// The FLAT key of the version's pulse rate, 96 /min.
const PULSE: &str = "vital_signs2/pulse_heart_beat/any_event:0/rate";

/// The place of the temperature's value in the composition.
const TEMPERATURE_VALUE: &str = "/content/0/data/events/0/data/items/0/value";

/// The place of the body weight's value in the composition.
const WEIGHT_VALUE: &str = "/content/1/data/events/0/data/items/0/value";

/// The edit page of the version.
fn edit_page() -> String {
    format!("/patients/{EHR}/compositions/{VERSION}/edit")
}

/// The composition of the version, as the reference model writes it.
pub(crate) fn stored() -> Value {
    let version = fixture("composition-version-1.json").expect("a fixture");
    let mut version: Value = serde_json::from_slice(version.as_ref()).expect("a version");
    let composition: Composition =
        from_canonical_value(&version["data"].take()).expect("a composition");
    to_canonical_value(&composition)
}

/// [`stored`] with `change` made to the value at `place`.
fn stored_with(place: &str, change: impl Fn(&mut Value)) -> Value {
    let mut composition = stored();
    change(composition.pointer_mut(place).expect("a value"));
    composition
}

/// [`stored`] with the temperature corrected to 37.9 Cel, stated in one
/// decimal, which takes the normal status of the old value with it.
pub(crate) fn corrected() -> Value {
    stored_with(TEMPERATURE_VALUE, |value| {
        *value = json!({"_type": "DV_QUANTITY", "magnitude": 37.9, "precision": 1, "units": "Cel"});
    })
}

/// The text of every input of the form of the version `composition`, as its
/// page posts it when nobody touched it.
pub(crate) fn untouched(composition: &Value) -> BTreeMap<String, String> {
    let opt = openehr_its::opt14::from_xml(&vital_signs()).expect("an OPT");
    let wt = build_web_template(&opt).expect("a Web Template");
    let composition: Composition = from_canonical_value(composition).expect("a composition");
    EditedComposition::open(&composition, &wt, "2026-12-22T10:00:00Z", Locale::En)
        .expect("the composition opens")
        .filled()
}

/// The version in the lifecycle state `state`, as the CDR answers it.
pub(crate) fn version_in(state: VersionLifecycleState) -> String {
    let version = fixture("composition-version-1.json").expect("a fixture");
    let mut version: Value = serde_json::from_slice(version.as_ref()).expect("a version");
    for (at, text) in [
        ("/lifecycle_state/value", state.rubric()),
        ("/lifecycle_state/defining_code/code_string", state.code()),
    ] {
        *version.pointer_mut(at).expect("the state of the version") = json!(text);
    }
    version.to_string()
}

/// Mounts the record header, the version, which is complete, and its template.
async fn serve_version(viewer: &Viewer) {
    serve_version_in(viewer, VersionLifecycleState::Complete).await;
}

/// Mounts the record header, the version in the lifecycle state `state` and
/// its template.
async fn serve_version_in(viewer: &Viewer, state: VersionLifecycleState) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_composition/{OBJECT}/version/{VERSION}"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(version_in(state), "application/json"),
        )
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
    lifecycle: &'static str,
    reason: &'static str,
    values: BTreeMap<String, String>,
}

/// An amendment of the temperature to 37.9 Cel.
fn posted() -> Posted {
    let mut values = untouched(&stored());
    values.insert(String::from(TEMPERATURE), String::from("37.9"));
    Posted {
        change_type: "250",
        lifecycle: "532",
        reason: "Corrected the reading",
        values,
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

/// Mounts a save of a complete version that answers the version `SAVED`,
/// matched on `composition` and the audit pair `change`.
async fn expect_save(viewer: &Viewer, composition: &Value, change: &str) {
    expect_save_in(viewer, VersionLifecycleState::Complete, composition, change).await;
}

/// [`expect_save`] of a version in the lifecycle state `state`.
async fn expect_save_in(
    viewer: &Viewer,
    state: VersionLifecycleState,
    composition: &Value,
    change: &str,
) {
    let state = format!("lifecycle_state.code_string=\"{}\"", state.code());
    Mock::given(method("PUT"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition/{OBJECT}"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("if-match", format!("\"{VERSION}\"").as_str()))
        .and(header("content-type", "application/json"))
        .and(header("prefer", "return=representation"))
        .and(header("openehr-version", state.as_str()))
        // NOTE: wiremock splits a header value at its commas, so the two pairs are matched apart.
        .and(headers(
            "openehr-audit-details",
            vec![change, "description.value=\"Corrected the reading\""],
        ))
        .and(body_json(composition))
        .respond_with(ResponseTemplate::new(200).insert_header("etag", format!("\"{SAVED}\"")))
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
        .equals("form.value.form.groups.0.name", "Body temperature")
        .equals(&format!("form.value.filled.{TEMPERATURE}"), "37.2")
        .equals(&format!("form.value.filled.{UNIT}"), "Cel")
        .equals("form.value.form.groups.0.fields.0.goes.0", "normal_status")
        .equals(&format!("form.value.filled.{WEIGHT}|magnitude"), "71.5")
        .equals(&format!("form.value.filled.{WEIGHT}|units"), "kg")
        .equals(&format!("form.value.filled.{WEIGHT}|magnitude_status"), "~")
        .equals("changeTypes.0", "250")
        .equals("changeTypes.1", "251")
        .equals("version.value.lifecycle", "532")
        .equals("version.value.nextStates.0", "532");
}

/// The states an edit page offers after each state (RM 1.2.0 common,
/// "Version Lifecycle"): the stored one first where a version may stay in it.
#[tokio::test]
async fn the_page_names_the_state_and_offers_those_that_may_follow() {
    use VersionLifecycleState::{Abandoned, Complete, Inactive, Incomplete};
    for (state, next) in [
        (Complete, vec!["532", "553", "800"]),
        (Incomplete, vec!["553", "532", "801"]),
        (Inactive, vec!["532", "553"]),
        (Abandoned, vec!["553"]),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_version_in(&viewer, state).await;
        viewer
            .app
            .get(edit_page())
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_inertia()
            .equals("version.value.lifecycle", state.code())
            .equals("version.value.nextStates", next);
    }
}

/// ITS-REST 1.1.0 overview, "openehr-version and openehr-audit-details": a
/// save that names no state makes the version complete.
#[tokio::test]
async fn a_corrected_draft_stays_a_draft() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let draft = VersionLifecycleState::Incomplete;
    serve_version_in(&viewer, draft).await;
    expect_save_in(
        &viewer,
        draft,
        &corrected(),
        "change_type.code_string=\"250\"",
    )
    .await;
    let mut form = posted();
    form.lifecycle = draft.code();
    save(&viewer, &session, &form)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
}

#[tokio::test]
async fn a_draft_is_completed_by_the_choice_of_that_state() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version_in(&viewer, VersionLifecycleState::Incomplete).await;
    expect_save(&viewer, &corrected(), "change_type.code_string=\"250\"").await;
    save(&viewer, &session, &posted())
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
}

#[tokio::test]
async fn a_state_that_may_not_follow_is_refused_and_no_save_is_sent() {
    for (state, chosen) in [
        (VersionLifecycleState::Incomplete, ""),
        (VersionLifecycleState::Complete, "801"),
        (VersionLifecycleState::Complete, "523"),
        (VersionLifecycleState::Inactive, "800"),
        (VersionLifecycleState::Abandoned, "532"),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_version_in(&viewer, state).await;
        refuse_saves(&viewer, 500).await;
        let mut form = posted();
        form.lifecycle = chosen;
        save(&viewer, &session, &form)
            .await
            .assert_invalid_messages(&[("lifecycle", "lifecycle")]);
    }
}

/// A person whose language writes a decimal comma reads and types one. The
/// stored numbers nobody touched stay, and a number with a point is refused.
#[tokio::test]
async fn a_dutch_form_shows_and_reads_a_decimal_comma() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let answer = viewer
        .app
        .get(edit_page())
        .header("accept-language", "nl-NL")
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer
        .assert_inertia()
        .equals(&format!("form.value.filled.{TEMPERATURE}"), "37,2")
        .equals(&format!("form.value.filled.{WEIGHT}|magnitude"), "71,5");

    let mut form = posted();
    for text in form.values.values_mut() {
        if ["71.5", "5.6"].contains(&text.as_str()) {
            *text = text.replace('.', ",");
        }
    }
    let save = async |form: &Posted| {
        viewer
            .app
            .put(format!("/patients/{EHR}/compositions/{VERSION}"))
            .header("referer", format!("http://localhost{}", edit_page()))
            .header("accept-language", "nl-NL")
            .json(form)
            .cookie(SESSION_COOKIE, &session)
            .await
    };
    for text in ["37.9", "1.037,9"] {
        form.values
            .insert(String::from(TEMPERATURE), String::from(text));
        let key = format!("values.{TEMPERATURE}");
        save(&form)
            .await
            .assert_invalid_messages(&[(key.as_str(), "decimal")]);
    }
    expect_save(&viewer, &corrected(), "change_type.code_string=\"250\"").await;
    form.values
        .insert(String::from(TEMPERATURE), String::from("37,9"));
    save(&form)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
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
    expect_save(&viewer, &corrected(), "change_type.code_string=\"250\"").await;
    save(&viewer, &session, &posted())
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
}

/// The answer to the amendment over a CDR that holds [`corrected`] as the
/// version `SAVED`, which the user committed with the audit `audit`: it loses
/// the first answer when `lost`, and refuses the write otherwise.
async fn save_again(audit: (&str, Option<&str>), lost: bool) -> laravel::testing::TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let mut held = corrected();
    held["uid"] = json!({"_type": "OBJECT_VERSION_ID", "value": SAVED});
    let ehr = format!("/ferroehr/rest/openehr/v1/ehr/{EHR}");
    let versions = format!("{ehr}/versioned_composition/{OBJECT}");
    let saved = format!("{versions}/version/{SAVED}");
    viewer
        .serve_version(&saved, VersionLifecycleState::Complete, &held)
        .await;
    let history = succession(VERSION, SAVED, audit, (&viewer.provider.uri(), USER));
    serve(&viewer, &format!("{versions}/revision_history"), &history).await;
    if lost {
        lose_the_answer(&viewer, "PUT", &format!("{ehr}/composition/{OBJECT}"), 412).await;
    } else {
        refuse_saves(&viewer, 412).await;
    }
    save(&viewer, &session, &posted()).await
}

#[tokio::test]
async fn an_amendment_whose_answers_were_lost_is_saved() {
    for lost in [true, false] {
        save_again(("250", Some("Corrected the reading")), lost)
            .await
            .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
    }
}

#[tokio::test]
async fn the_same_document_with_another_reason_or_change_type_is_a_newer_version() {
    for audit in [
        ("250", Some("Another reason")),
        ("250", None),
        ("251", Some("Corrected the reading")),
    ] {
        save_again(audit, false)
            .await
            .assert_invalid_messages(&[("version", "stale")]);
    }
}

#[tokio::test]
async fn a_modification_carries_its_own_change_type() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    expect_save(&viewer, &corrected(), "change_type.code_string=\"251\"").await;
    let mut form = posted();
    form.change_type = "251";
    save(&viewer, &session, &form)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
}

#[tokio::test]
async fn a_value_the_form_left_alone_keeps_what_the_form_does_not_show() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    expect_save(&viewer, &stored(), "change_type.code_string=\"250\"").await;
    let mut form = posted();
    form.values = untouched(&stored());
    save(&viewer, &session, &form)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
}

#[tokio::test]
async fn a_changed_weight_keeps_its_unit_and_the_status_the_form_shows() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let expected = stored_with(WEIGHT_VALUE, |value| value["magnitude"] = json!(72.0));
    expect_save(&viewer, &expected, "change_type.code_string=\"250\"").await;
    let mut form = posted();
    form.values = untouched(&stored());
    form.values
        .insert(format!("{WEIGHT}|magnitude"), String::from("72"));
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
    // The tree of the event holds nothing but the pulse rate, which the template does not ask.
    expected
        .pointer_mut("/content/3/data/events/0/data")
        .and_then(Value::as_object_mut)
        .expect("the tree")
        .remove("items");
    expect_save(&viewer, &expected, "change_type.code_string=\"250\"").await;
    let mut form = posted();
    form.values = untouched(&stored());
    form.values
        .insert(format!("{PULSE}|magnitude"), String::new());
    form.values.insert(format!("{PULSE}|units"), String::new());
    save(&viewer, &session, &form)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{SAVED}"));
}

#[tokio::test]
async fn a_required_value_is_not_cleared_and_no_save_is_sent() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let mut form = posted();
    form.values.insert(String::from(TEMPERATURE), String::new());
    form.values.insert(String::from(UNIT), String::new());
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(&format!("values.{TEMPERATURE}"), "required")]);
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
async fn a_version_the_template_refuses_names_the_value_it_does_not_allow() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    refuse_saves(&viewer, 422).await;
    let mut form = posted();
    // The height of the version is in a unit its template does not list.
    let height = form
        .values
        .iter()
        .find_map(|(key, text)| (text == "[ft_i]").then(|| key.clone()))
        .expect("the height's unit");
    let field = format!("values.{height}");
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(field.as_str(), "unlisted")]);

    // With a listed unit the refusal is about something the form cannot name.
    form.values.insert(height, String::from("cm"));
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("cdr", "refused:422")]);
}

/// A value the CDR refuses beside the stored one its template does not allow is
/// marked too.
#[tokio::test]
async fn a_refused_version_names_the_field_the_cdr_names() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let magnitude = format!("{TEMPERATURE_ELEMENT}/value/magnitude");
    Mock::given(method("PUT"))
        .and(path_regex(r"/ehr/[0-9a-f-]+/composition/[0-9a-f-]+$"))
        .and(header("prefer", "return=representation"))
        .respond_with(not_allowed(&[magnitude.as_str()]))
        .mount(&viewer.cdr)
        .await;
    let mut form = posted();
    let height = form
        .values
        .iter()
        .find_map(|(key, text)| (text == "[ft_i]").then(|| key.clone()))
        .expect("the height's unit");
    let (field, unlisted) = (format!("values.{TEMPERATURE}"), format!("values.{height}"));
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(field.as_str(), "refused"), (unlisted.as_str(), "unlisted")]);

    form.values.insert(height, String::from("cm"));
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(field.as_str(), "refused")]);
}

/// A new version names each value its form refuses, one that is typed wrong and
/// one that cannot be cleared.
#[tokio::test]
async fn a_save_names_each_refused_value_and_none_is_sent() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_version(&viewer).await;
    let mut form = posted();
    form.values.insert(String::from(TEMPERATURE), String::new());
    form.values.insert(String::from(UNIT), String::new());
    form.values
        .insert(format!("{PULSE}|magnitude"), String::from("fast"));
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[
            (&format!("values.{TEMPERATURE}"), "required"),
            (&format!("values.{PULSE}|magnitude"), "decimal"),
        ]);
}
