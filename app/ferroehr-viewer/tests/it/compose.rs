// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A new composition over a `wiremock` CDR: the form is built from the
//! template's operational template (ITS-REST 1.1.0 Definition API), and a
//! commit is a `POST` of a FLAT document with the template id in
//! `openehr-template-id` (ITS-REST 1.1.0 EHR API, Simplified Formats).
//!
//! The template is the CKM vital signs OPT of the corpus.

use std::collections::BTreeMap;

use app::cdr::compose::{FlatDocument, FlatValue};
use laravel::testing::MakesHttpRequests as _;
use serde::Serialize;
use wiremock::matchers::{body_json, header, method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, CALLER, SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The template the form is built from, as the CDR lists it.
const TEMPLATE: &str = "Vital signs";

/// The version id the CDR gives the new composition.
const CREATED: &str = "8c1e5a37-2d4f-4b6a-9e0c-1f2a3b4c5d6e::example.cdr::1";

/// The temperature's magnitude, as the form names it.
pub(crate) const TEMPERATURE: &str =
    "vital_signs2/body_temperature/any_event:0/temperature|magnitude";

/// The key the decimals of the temperature are written under.
const PRECISION: &str = "vital_signs2/body_temperature/any_event:0/temperature|precision";

/// The temperature's unit, as the form names it.
pub(crate) const UNIT: &str = "vital_signs2/body_temperature/any_event:0/temperature|units";

/// The magnitude of the pulse, an entry of its own.
pub(crate) const PULSE: &str = "vital_signs2/pulse_heart_beat/any_event:0/rate|magnitude";

/// The new composition page of the invented EHR.
fn page() -> String {
    format!("/patients/{EHR}/compositions/new")
}

/// The CKM vital signs operational template of the corpus.
pub(crate) fn vital_signs() -> String {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/templates/ckm/vital-signs.opt");
    std::fs::read_to_string(file).expect("the corpus holds the vital signs template")
}

/// Mounts the reads of the record header, the template list and the
/// template.
async fn serve_form(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/openehr/v1/definition/template/adl1.4"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("templates-adl1.4.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/ferroehr/rest/openehr/v1/definition/template/adl1.4/Vital%20signs",
        ))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("accept", "application/xml"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(vital_signs(), "application/xml"))
        .mount(&viewer.cdr)
        .await;
}

/// The form as the page posts it.
#[derive(Serialize)]
struct Posted {
    template: &'static str,
    start: &'static str,
    setting: &'static str,
    values: BTreeMap<&'static str, &'static str>,
}

/// A form with a temperature of 37.5 Cel.
fn posted() -> Posted {
    Posted {
        template: TEMPLATE,
        start: "2026-12-18T10:10:00Z",
        setting: "232",
        values: BTreeMap::from([(TEMPERATURE, "37.5"), (UNIT, "Cel")]),
    }
}

/// Posts `form` as the signed-in user of `session`.
async fn commit(viewer: &Viewer, session: &str, form: &Posted) -> laravel::testing::TestResponse {
    viewer
        .app
        .post(page())
        .header("referer", format!("http://localhost{}", page()))
        .json(form)
        .cookie(SESSION_COOKIE, session)
        .await
}

/// Answers every commit with `status`.
async fn refuse_commits(viewer: &Viewer, status: u16) {
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition"
        )))
        .respond_with(ResponseTemplate::new(status))
        .mount(&viewer.cdr)
        .await;
}

/// The `ctx/` keys of a commit by the test user at the test site.
fn context() -> FlatDocument {
    let text = |value: &str| FlatValue::Text(value.to_owned());
    FlatDocument::from([
        (String::from("ctx/language"), text("en")),
        (String::from("ctx/territory"), text("NL")),
        (String::from("ctx/composer_name"), text("Synthetic User")),
        (String::from("ctx/setting"), text("232")),
        (String::from("ctx/time"), text("2026-12-18T10:10:00Z")),
        (
            String::from("ctx/health_care_facility|name"),
            text("Example Hospital"),
        ),
    ])
}

#[tokio::test]
async fn the_new_composition_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer.app.get(page()).await.assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_lists_the_templates_before_one_is_picked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    let answer = viewer
        .app
        .get(page())
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer
        .assert_inertia()
        .component("Record/NewComposition")
        .equals("templates.state", "read")
        .has_count("templates.value", 3)
        .equals("templates.value.0", "Example vital signs.v1")
        .equals("template", Option::<String>::None)
        .equals("form", Option::<String>::None);
}

#[tokio::test]
async fn a_template_builds_its_form_by_item() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    let answer = viewer
        .app
        .get(format!("{}?template=Vital%20signs", page()))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer
        .assert_inertia()
        .equals("template", TEMPLATE)
        .equals("form.state", "read")
        .equals("form.value.language", "en")
        .has_count("form.value.settings", 14)
        .equals("form.value.groups.0.name", "Body temperature")
        .equals(
            "form.value.groups.0.archetype",
            "OBSERVATION.body_temperature.v2",
        )
        .equals("form.value.groups.0.fields.0.label", "Temperature")
        .equals("form.value.groups.0.fields.0.inputs.0.key", TEMPERATURE)
        .equals("form.value.groups.0.fields.0.inputs.0.kind", "DECIMAL")
        .equals("form.value.groups.0.fields.0.inputs.1.key", UNIT)
        .equals(
            "form.value.groups.0.fields.0.inputs.1.choices.0.value",
            "Cel",
        )
        .equals("form.value.groups.1.name", "Blood pressure")
        .has_count("form.value.groups", 8);
}

#[tokio::test]
async fn a_template_the_cdr_does_not_hold_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path_regex(r"/definition/template/adl1\.4/.+$"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    serve_form(&viewer).await;
    let answer = viewer
        .app
        .get(format!("{}?template=Unknown.v1", page()))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer
        .assert_inertia()
        .equals("form.state", "failed")
        .equals("form.failure.kind", "refused")
        .equals("form.failure.status", 404)
        .equals("templates.state", "read");
}

#[tokio::test]
async fn a_commit_posts_the_flat_document_with_its_template_and_opens_it() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    let mut expected = context();
    expected.insert(String::from(TEMPERATURE), FlatValue::Decimal(37.5));
    expected.insert(String::from(PRECISION), FlatValue::Integer(1));
    expected.insert(String::from(UNIT), FlatValue::Text(String::from("Cel")));
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("content-type", "application/openehr.wt.flat+json"))
        .and(header("openehr-template-id", TEMPLATE))
        .and(header("prefer", "return=representation"))
        .and(body_json(&expected))
        .respond_with(ResponseTemplate::new(201).insert_header("etag", format!("W/\"{CREATED}\"")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    commit(&viewer, &session, &posted())
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{CREATED}"));
}

/// The invented party the CDR knows the signed-in user as, under another
/// name than their token has.
pub(crate) const PERSON: &str = r#"{"party":{"_type":"PARTY_IDENTIFIED",
    "external_ref":{"_type":"PARTY_REF","namespace":"demographic","type":"PERSON",
        "id":{"_type":"HIER_OBJECT_ID","value":"0190a6b2-0000-7000-8000-000000000001"}},
    "name":"Dr. Synthetic User",
    "identifiers":[{"_type":"DV_IDENTIFIER","issuer":"https://login.example","id":"user-1","type":"oauth2"}]}}"#;

/// Mounts the CDR's answer that the signed-in user is [`PERSON`].
pub(crate) async fn serve_person(viewer: &Viewer) {
    Mock::given(method("GET"))
        .and(path(CALLER))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(PERSON, "application/json"))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
}

/// The composer is the `PERSON` the CDR knows (RM 1.2.0
/// `COMPOSITION.composer`), never the name in the token.
#[tokio::test]
async fn a_professional_composes_as_the_person_the_cdr_knows() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    serve_person(&viewer).await;
    viewer
        .app
        .get(format!("{}?template=Vital%20signs", page()))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("composer.value", "Dr. Synthetic User");

    let mut expected = context();
    expected.remove("ctx/composer_name");
    for (key, text) in [
        ("|name", "Dr. Synthetic User"),
        ("|id", "0190a6b2-0000-7000-8000-000000000001"),
        ("|id_namespace", "demographic"),
        ("/_identifier:0|id", "user-1"),
        ("/_identifier:0|issuer", "https://login.example"),
        ("/_identifier:0|type", "oauth2"),
    ] {
        let key = format!("vital_signs2/composer{key}");
        expected.insert(key, FlatValue::Text(text.to_owned()));
    }
    expected.insert(String::from(TEMPERATURE), FlatValue::Decimal(37.5));
    expected.insert(String::from(PRECISION), FlatValue::Integer(1));
    expected.insert(String::from(UNIT), FlatValue::Text(String::from("Cel")));
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition"
        )))
        .and(body_json(&expected))
        .respond_with(ResponseTemplate::new(201).insert_header("etag", format!("W/\"{CREATED}\"")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    commit(&viewer, &session, &posted())
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{CREATED}"));
}

/// Without knowing who writes it, no composition is sent.
#[tokio::test]
async fn a_failed_read_of_the_caller_commits_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    Mock::given(method("GET"))
        .and(path(CALLER))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/composition$"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    commit(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("cdr", "refused:503")]);
}

#[tokio::test]
async fn an_empty_value_writes_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition"
        )))
        .and(body_json(context()))
        .respond_with(ResponseTemplate::new(201).insert_header("etag", format!("W/\"{CREATED}\"")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let mut form = posted();
    form.values = BTreeMap::from([(TEMPERATURE, " "), (UNIT, "")]);
    commit(&viewer, &session, &form)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{CREATED}"));
}

/// A quantity has a unit (RM 1.2.0 `DV_QUANTITY.units`, 1..1), so a number
/// without one is told at its field, and no document reaches the CDR.
#[tokio::test]
async fn a_number_without_its_unit_is_refused_at_the_unit_before_it_is_sent() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition"
        )))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let mut form = posted();
    form.values = BTreeMap::from([(TEMPERATURE, "37.5"), (UNIT, "")]);
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(&format!("values.{UNIT}"), "required")]);
}

#[tokio::test]
async fn a_document_the_cdr_cannot_read_keeps_the_input_with_its_400() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 400).await;
    commit(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("cdr", "refused:400")]);
}

#[tokio::test]
async fn a_commit_the_cdr_forbids_keeps_the_input_with_its_403() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 403).await;
    commit(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn a_conflicting_commit_keeps_the_input_with_its_409() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 409).await;
    commit(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("cdr", "refused:409")]);
}

#[tokio::test]
async fn a_document_the_template_refuses_keeps_the_input_with_its_422() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 422).await;
    commit(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("cdr", "refused:422")]);
}

/// The RM path of the temperature's element in the template.
pub(crate) const TEMPERATURE_ELEMENT: &str = "/content[openEHR-EHR-OBSERVATION.body_temperature.v2]/data[at0002]\
    /events[at0003]/data[at0001]/items[at0004]";

/// The CDR's `422` that names each of `paths`.
pub(crate) fn not_allowed(paths: &[&str]) -> ResponseTemplate {
    let errors: Vec<_> = paths
        .iter()
        .map(|path| format!(r#"{{"path":"{path}","detail":"not allowed there"}}"#))
        .collect();
    let errors = errors.join(",");
    let problem = format!(r#"{{"type":"about:blank","status":422,"errors":[{errors}]}}"#);
    ResponseTemplate::new(422).set_body_raw(problem, "application/problem+json")
}

/// The CDR names the refused nodes by their RM path: one that leads to a field
/// is told there, one that does not by its names.
#[tokio::test]
async fn a_refused_document_names_the_field_the_cdr_names() {
    let magnitude = format!("{TEMPERATURE_ELEMENT}/value/magnitude");
    let entry = "/content[openEHR-EHR-OBSERVATION.body_temperature.v2]/protocol[at0020]";
    let field = format!("values.{TEMPERATURE}");
    let at_the_field = (field.as_str(), "refused");
    let named = [("cdr", "refused:422"), ("refused", "Body temperature")];
    for (paths, messages) in [
        (vec![magnitude.as_str()], vec![at_the_field]),
        (vec![TEMPERATURE_ELEMENT], vec![at_the_field]),
        (vec![entry], named.to_vec()),
        (
            vec![magnitude.as_str(), entry],
            [vec![at_the_field], named.to_vec()].concat(),
        ),
        (vec!["/nowhere"], vec![("cdr", "refused:422")]),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_form(&viewer).await;
        Mock::given(method("POST"))
            .and(path(format!(
                "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition"
            )))
            .and(header("prefer", "return=representation"))
            .respond_with(not_allowed(&paths))
            .mount(&viewer.cdr)
            .await;
        commit(&viewer, &session, &posted())
            .await
            .assert_invalid_messages(&messages);
    }
}

#[tokio::test]
async fn a_key_the_form_does_not_have_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 500).await;
    let mut form = posted();
    form.values.insert("vital_signs2/category|code", "433");
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("values", "unknown")]);
}

#[tokio::test]
async fn a_dutch_commit_writes_a_decimal_comma_as_a_number() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    let mut expected = context();
    expected.insert(String::from(TEMPERATURE), FlatValue::Decimal(37.5));
    expected.insert(String::from(PRECISION), FlatValue::Integer(1));
    expected.insert(String::from(UNIT), FlatValue::Text(String::from("Cel")));
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition"
        )))
        .and(body_json(&expected))
        .respond_with(ResponseTemplate::new(201).insert_header("etag", format!("W/\"{CREATED}\"")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let mut form = posted();
    form.values.insert(TEMPERATURE, "37,5");
    viewer
        .app
        .post(page())
        .header("referer", format!("http://localhost{}", page()))
        .header("accept-language", "nl")
        .json(&form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/compositions/{CREATED}"));
}

#[tokio::test]
async fn a_value_its_input_refuses_is_named_by_its_key() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 500).await;
    let mut form = posted();
    form.values.insert(TEMPERATURE, "warm");
    let key = format!("values.{TEMPERATURE}");
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(key.as_str(), "decimal")]);
}

#[tokio::test]
async fn a_unit_outside_the_template_list_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 500).await;
    let mut form = posted();
    form.values.insert(UNIT, "[degF]");
    let key = format!("values.{UNIT}");
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(key.as_str(), "choice")]);
}

/// The setting is the one a person picked: none is assumed.
#[tokio::test]
async fn a_composition_without_a_setting_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 500).await;
    let mut form = posted();
    form.setting = "";
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("setting", "setting")]);
}

#[tokio::test]
async fn a_setting_of_no_code_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 500).await;
    let mut form = posted();
    form.setting = "999";
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("setting", "setting")]);
}

#[tokio::test]
async fn a_start_of_no_instant_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    refuse_commits(&viewer, 500).await;
    let mut form = posted();
    form.start = "yesterday";
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("start", "start")]);
}

#[tokio::test]
async fn a_site_without_a_territory_writes_no_composition() {
    let viewer = Viewer::without_territory()
        .await
        .expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition"
        )))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    commit(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("territory", "none")]);
}

/// Every value the form refuses is named by one answer, in whichever entry it
/// stands.
#[tokio::test]
async fn a_commit_names_each_refused_value_and_nothing_is_sent() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await;
    Mock::given(method("POST"))
        .and(path_regex(r"/composition$"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let mut form = posted();
    form.values.insert(TEMPERATURE, "warm");
    form.values.insert(PULSE, "fast");
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[
            (&format!("values.{TEMPERATURE}"), "decimal"),
            (&format!("values.{PULSE}"), "decimal"),
        ])
        .assert_valid(&[&format!("values.{UNIT}")]);
}
