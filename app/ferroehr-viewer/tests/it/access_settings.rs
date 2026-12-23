// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access settings over a `wiremock` CDR: the page reads the
//! current `EHR_ACCESS` and its revision history from the CDR's extension
//! routes and draws the directives of its `ACCESS_DIRECTIVE_SETTINGS`.
#![expect(
    clippy::disallowed_types,
    reason = "a written settings document is asserted member by member over its canonical JSON"
)]

use laravel::testing::MakesHttpRequests as _;
use openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use serde::Serialize;
use serde_json::json;
use wiremock::matchers::{body_string_contains, header, headers, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The `EHR_ACCESS` of the invented EHR at the CDR.
fn access_path() -> String {
    format!("/ferroehr/rest/extensions/v1/ehr/{EHR}/ehr_access")
}

/// Mounts the record's reads and the revision history of its settings.
async fn serve_access(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/ehr/{EHR}/versioned_ehr_access/revision_history"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("ehr-access-history.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_access_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_access_page_draws_each_directive_and_the_versions() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    Mock::given(method("GET"))
        .and(path(access_path()))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("ehr-access.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Access")
        .equals("settings.state", "read")
        .equals("settings.value.kind", "directives")
        .equals("settings.value.number", 2)
        .equals("settings.value.defaultAccess", "open")
        .has_count("settings.value.directives", 3)
        .equals(
            "settings.value.directives.0.name",
            "Mental health notes hidden",
        )
        .equals("settings.value.directives.0.kind", "restriction")
        .equals("settings.value.directives.0.effect", "deny")
        .equals(
            "settings.value.directives.0.covers.0.0.kind",
            "sensitivities",
        )
        .equals(
            "settings.value.directives.0.covers.0.0.values.0",
            "mental health",
        )
        .equals("settings.value.directives.0.from", "2026-11-30T00:00:00Z")
        .equals("settings.value.directives.0.until", Option::<String>::None)
        .equals("settings.value.directives.0.emergency", true)
        .equals("settings.value.directives.1.purposes.0", "research")
        .has_count("settings.value.directives.1.covers", 0)
        .equals("settings.value.directives.2.names.0.0.kind", "party")
        .has_count("revisions.value", 2)
        .equals("revisions.value.0.number", 2);
}

#[tokio::test]
async fn settings_the_cdr_refuses_are_drawn_as_their_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("settings.state", "failed")
        .equals("settings.failure.kind", "refused")
        .equals("settings.failure.status", 404)
        .equals("revisions.state", "read");
}

#[tokio::test]
async fn settings_of_another_scheme_are_named_and_not_read() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    let access = access_with(r#"{ "_type": "EXAMPLE_SCHEME", "rules": [] }"#);
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(access, "application/json"))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_inertia()
        .equals("settings.value.kind", "other")
        .equals("settings.value.scheme", "EXAMPLE_SCHEME");
}

#[tokio::test]
async fn directive_settings_that_do_not_read_are_drawn_as_unreadable() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    let access = access_with(r#"{ "_type": "ACCESS_DIRECTIVE_SETTINGS", "directives": "none" }"#);
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(access, "application/json"))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_inertia()
        .equals("settings.state", "failed")
        .equals("settings.failure.kind", "unreadable");
}

/// The `EHR_ACCESS` of the fixture with `settings` in place of its own.
fn access_with(settings: &str) -> String {
    format!(
        r#"{{ "_type": "EHR_ACCESS", "archetype_node_id": "openEHR-EHR-EHR_ACCESS.generic.v1",
        "name": {{ "_type": "DV_TEXT", "value": "EHR access" }},
        "uid": {{ "_type": "OBJECT_VERSION_ID", "value": "5b1e7c40-3d2a-4f68-9e15-7a2c8d4b6f90::example.cdr::2" }},
        "settings": {settings} }}"#
    )
}

/// The version the fixture holds, which a save replaces.
const VERSION: &str = "5b1e7c40-3d2a-4f68-9e15-7a2c8d4b6f90::example.cdr::2";

/// One directive as the edit form posts it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    #[serde(skip_serializing_if = "Option::is_none")]
    kept: Option<usize>,
    name: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effect: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    until: Option<&'static str>,
    emergency: bool,
    #[serde(flatten)]
    scope: serde_json::Value,
}

/// The edit form's post.
#[derive(Serialize)]
struct Edit {
    version: &'static str,
    directives: Vec<Row>,
    reason: &'static str,
}

/// A row that keeps the stored directive at `kept`.
fn kept(kept: usize, name: &'static str, emergency: bool) -> Row {
    Row {
        kept: Some(kept),
        name,
        kind: None,
        effect: None,
        from: None,
        until: None,
        emergency,
        scope: json!({}),
    }
}

/// A row that adds a directive of `kind` and `effect`.
fn added(kind: &'static str, effect: &'static str) -> Row {
    Row {
        kept: None,
        name: "Added",
        kind: Some(kind),
        effect: Some(effect),
        from: None,
        until: None,
        emergency: false,
        scope: json!({}),
    }
}

/// Mounts the record's reads and its current `EHR_ACCESS`.
async fn serve_current(viewer: &Viewer) {
    serve_access(viewer).await;
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("ehr-access.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
}

/// `edit` put as the signed-in user of `session`.
async fn put(viewer: &Viewer, session: &str, edit: &Edit) -> laravel::testing::TestResponse {
    viewer
        .app
        .put(format!("/patients/{EHR}/access"))
        .header(
            "referer",
            format!("http://localhost/patients/{EHR}/access/edit"),
        )
        .json(edit)
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn the_edit_page_draws_the_directives_and_their_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access/edit"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/AccessEdit")
        .equals("settings.value.version", VERSION)
        .has_count("settings.value.directives", 3);
}

#[tokio::test]
async fn a_save_keeps_renames_removes_and_adds_directives() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    Mock::given(method("PUT"))
        .and(path(access_path()))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("if-match", format!("\"{VERSION}\"").as_str()))
        // NOTE: wiremock splits a header value at its commas, so the two pairs are matched apart.
        .and(headers(
            "openehr-audit-details",
            vec![
                "change_type.code_string=\"251\"",
                "description.value=\"Patient asked on the phone\"",
            ],
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let mut consent = added("consent", "permit");
    consent.from = Some("2027-01-01");
    consent.until = Some("2027-01-31");
    let edit = Edit {
        version: VERSION,
        directives: vec![
            kept(2, "GP Lou may read everything", false),
            kept(0, "Mental health notes hidden", false),
            consent,
        ],
        reason: "Patient asked on the phone",
    };
    put(&viewer, &session, &edit)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/access"));

    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    let sent = received
        .iter()
        .find(|request| request.method.as_str() == "PUT")
        .expect("the PUT");
    let access: EhrAccess =
        openehr_its::json::from_canonical_slice(&sent.body).expect("an EHR_ACCESS");
    let settings: AccessDirectiveSettings = openehr_its::json::from_canonical_json(
        &openehr_its::json::to_canonical_json(access.settings.as_ref().expect("settings")),
    )
    .expect("access directive settings");
    let directives = settings.directives.expect("directives").into_vec();
    let names: Vec<&str> = directives.iter().map(|d| text_of(&d.name)).collect();
    assert_eq!(
        names,
        [
            "GP Lou may read everything",
            "Mental health notes hidden",
            "Added"
        ]
    );
    assert!(directives[0].applies_to.is_some(), "the GP's party is kept");
    assert!(
        directives[1].data.is_some(),
        "the restriction's data are kept"
    );
    assert!(!directives[1].emergency_override, "the override is cleared");
    let period = directives[2].time_validity.as_ref().expect("a period");
    assert_eq!(
        period.lower.as_ref().map(|day| day.value.as_str()),
        Some("2027-01-01T00:00:00Z")
    );
    assert_eq!(
        period.upper.as_ref().map(|day| day.value.as_str()),
        Some("2027-02-01T00:00:00Z"),
        "the period ends with its last day"
    );
    assert_eq!(directives[2].kind.defining_code.code_string, "consent");
    assert_eq!(settings.default_access.defining_code.code_string, "open");
}

#[tokio::test]
async fn a_kept_directive_keeps_the_code_of_its_name() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    let stored = fixture("ehr-access.json").expect("a fixture");
    let plain = r#"{ "_type": "DV_TEXT", "value": "No research use" }"#;
    assert!(stored.contains(plain), "the fixture holds the plain name");
    let coded = stored.replace(
        plain,
        r#"{ "_type": "DV_CODED_TEXT", "value": "No research use", "defining_code": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" }, "code_string": "at0009" } }"#,
    );
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(coded, "application/json"))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("PUT"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let edit = Edit {
        version: VERSION,
        directives: vec![kept(1, "No research use", false)],
        reason: "Patient asked on the phone",
    };
    put(&viewer, &session, &edit)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/access"));
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    let sent = received
        .iter()
        .find(|request| request.method.as_str() == "PUT")
        .expect("the PUT");
    assert!(String::from_utf8_lossy(&sent.body).contains("at0009"));
}

/// The text of a `DV_TEXT`.
fn text_of(text: &DvText) -> &str {
    match text {
        DvText::DvText(plain) => &plain.value,
        DvText::DvCodedText(coded) => &coded.value,
    }
}

#[tokio::test]
async fn a_directive_the_form_cannot_commit_is_refused_on_the_form() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    let mut backwards = added("consent", "permit");
    backwards.from = Some("2027-02-01");
    backwards.until = Some("2027-01-01");
    for (row, message) in [
        (added("restriction", "permit"), "effect"),
        (added("controller_rule", "deny"), "kind"),
        (backwards, "period"),
        (kept(7, "Gone", false), "kept"),
    ] {
        let edit = Edit {
            version: VERSION,
            directives: vec![row],
            reason: "Patient asked",
        };
        put(&viewer, &session, &edit)
            .await
            .assert_invalid_messages(&[("directives", message)]);
    }
    let blank = Edit {
        version: VERSION,
        directives: vec![kept(0, "  ", false)],
        reason: "Patient asked",
    };
    put(&viewer, &session, &blank)
        .await
        .assert_invalid_messages(&[("directives.0.name", "name")]);
}

#[tokio::test]
async fn a_newer_version_of_the_settings_keeps_the_input_and_says_so() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    Mock::given(method("PUT"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(412))
        .mount(&viewer.cdr)
        .await;
    let edit = Edit {
        version: VERSION,
        directives: vec![kept(0, "Mental health notes hidden", true)],
        reason: "Patient asked",
    };
    put(&viewer, &session, &edit)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

#[tokio::test]
async fn a_refused_save_of_the_settings_carries_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    Mock::given(method("PUT"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let edit = Edit {
        version: VERSION,
        directives: vec![kept(0, "Mental health notes hidden", true)],
        reason: "Patient asked",
    };
    put(&viewer, &session, &edit)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn settings_of_another_scheme_are_not_edited() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            access_with(r#"{ "_type": "EXAMPLE_SCHEME", "rules": [] }"#),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    let edit = Edit {
        version: VERSION,
        directives: Vec::new(),
        reason: "Patient asked",
    };
    put(&viewer, &session, &edit)
        .await
        .assert_invalid_messages(&[("scheme", "other")]);
}

/// The composition the record holds, as the query lists it.
const NOTE: &str = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f80";

/// Mounts the record's compositions, its kinds of document with their
/// counts, the CDR's templates and the name of the GP.
async fn serve_choices(viewer: &Viewer) {
    let row = |columns: serde_json::Value| {
        ResponseTemplate::new(200).set_body_json(json!({ "rows": columns }))
    };
    for (query, rows) in [
        (
            "SELECT c/uid/value, c/name/value",
            json!([[
                format!("{NOTE}::example.cdr::1"),
                "Admission note",
                "2026-12-16T19:32:00Z"
            ]]),
        ),
        (
            "SELECT DISTINCT c/archetype_details",
            json!([["Example vital signs.v1"]]),
        ),
        ("AND c/archetype_details/template_id/value", json!([[3]])),
    ] {
        Mock::given(method("POST"))
            .and(path("/ferroehr/rest/openehr/v1/query/aql"))
            .and(body_string_contains(query))
            .respond_with(row(rows))
            .with_priority(1)
            .mount(&viewer.cdr)
            .await;
    }
    for (adl, name) in [
        ("adl1.4", "templates-adl1.4.json"),
        ("adl2", "templates-adl2.json"),
    ] {
        Mock::given(method("GET"))
            .and(path(format!(
                "/ferroehr/rest/openehr/v1/definition/template/{adl}"
            )))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(fixture(name).expect("a fixture"), "application/json"),
            )
            .mount(&viewer.cdr)
            .await;
    }
}

/// The directives of the `EHR_ACCESS` the viewer put.
async fn sent(viewer: &Viewer) -> Vec<serde_json::Value> {
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    let put = received
        .iter()
        .find(|request| request.method.as_str() == "PUT")
        .expect("the PUT");
    let access: serde_json::Value = serde_json::from_slice(&put.body).expect("JSON");
    access["settings"]["directives"]
        .as_array()
        .cloned()
        .expect("directives")
}

#[tokio::test]
async fn the_edit_page_offers_documents_and_kinds_with_what_they_cover_now() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    serve_choices(&viewer).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access/edit"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("documents.value.0.voId", NOTE)
        .equals("documents.value.0.name", "Admission note")
        .equals("kinds.value.0.id", "Example vital signs.v1")
        .equals("kinds.value.0.held", 3)
        .equals("kinds.value.1.held", 0);
}

#[tokio::test]
async fn a_kind_of_document_is_hidden_from_everyone_except_the_gp() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    serve_choices(&viewer).await;
    Mock::given(method("PUT"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let gp = json!({ "uid": "4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e01", "kind": "PERSON" });
    let mut hidden = added("restriction", "deny");
    hidden.emergency = true;
    hidden.scope =
        json!({ "covers": "kinds", "kinds": ["Example vital signs.v1"], "except": [gp] });
    let mut note = added("restriction", "deny");
    note.scope = json!({ "covers": "documents", "documents": [NOTE], "names": [gp] });
    let edit = Edit {
        version: VERSION,
        directives: vec![kept(0, "Mental health notes hidden", true), hidden, note],
        reason: "Patient asked",
    };
    put(&viewer, &session, &edit)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/access"));
    let sent = sent(&viewer).await;
    assert_eq!(3, sent.len());
    assert_eq!(
        json!(["Example vital signs.v1"]),
        sent[1]["data"][0]["templates"]
    );
    assert_eq!(serde_json::Value::Null, sent[1]["applies_to"]);
    assert_eq!(
        "permit",
        sent[1]["exceptions"][0]["effect"]["defining_code"]["code_string"]
    );
    assert_eq!(
        gp["uid"],
        sent[1]["exceptions"][0]["applies_to"][0]["party"]["id"]["value"]
    );
    assert_eq!(json!(true), sent[1]["emergency_override"]);
    assert_eq!(NOTE, sent[2]["data"][0]["objects"][0]["id"]["value"]);
    assert_eq!(gp["uid"], sent[2]["applies_to"][0]["party"]["id"]["value"]);
}

#[tokio::test]
async fn a_choice_the_cdr_does_not_hold_is_refused_before_the_write() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    serve_choices(&viewer).await;
    for (scope, message) in [
        (
            json!({ "covers": "kinds", "kinds": ["mental health"] }),
            "gone",
        ),
        (json!({ "covers": "documents", "documents": [EHR] }), "gone"),
        (json!({ "covers": "kinds", "kinds": [] }), "covers"),
        (json!({ "covers": "categories" }), "covers"),
        (
            json!({ "names": [{ "uid": NOTE, "kind": "ROLE" }] }),
            "party",
        ),
    ] {
        let mut row = added("restriction", "deny");
        row.scope = scope;
        let edit = Edit {
            version: VERSION,
            directives: vec![row],
            reason: "Patient asked",
        };
        put(&viewer, &session, &edit)
            .await
            .assert_invalid_messages(&[("directives", message)]);
    }
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    assert!(received.iter().all(|one| one.method.as_str() != "PUT"));
}

#[tokio::test]
async fn a_stored_exception_and_its_period_are_drawn() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    serve_choices(&viewer).await;
    let term = |code: &str, terminology: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": code, "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": terminology }, "code_string": code } })
    };
    let settings = json!({
        "_type": "ACCESS_DIRECTIVE_SETTINGS",
        "default_access": term("open", "openehr_access"),
        "directives": [{
            "_type": "ACCESS_DIRECTIVE", "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": "Hidden, except from Dr. Smit" },
            "kind": term("restriction", "openehr_access"),
            "effect": term("deny", "HL7_ConsentProvisionType"),
            "data": [{ "_type": "ACCESS_DATA_SCOPE",
                "objects": [{ "_type": "OBJECT_REF", "namespace": "local", "type": "VERSIONED_COMPOSITION",
                    "id": { "_type": "HIER_OBJECT_ID", "value": NOTE } }],
                "recorded": { "_type": "DV_INTERVAL", "lower": { "_type": "DV_DATE_TIME", "value": "2026-12-01T00:00:00Z" },
                    "lower_unbounded": false, "upper_unbounded": true, "lower_included": true, "upper_included": false } }],
            "exceptions": [{ "_type": "ACCESS_DIRECTIVE", "archetype_node_id": "at0001",
                "name": { "_type": "DV_TEXT", "value": "Dr. Smit" },
                "kind": term("consent", "openehr_access"),
                "effect": term("permit", "HL7_ConsentProvisionType"),
                "applies_to": [{ "_type": "ACCESS_ACTOR_SCOPE", "party": { "_type": "PARTY_REF",
                    "namespace": "demographic", "type": "PERSON",
                    "id": { "_type": "HIER_OBJECT_ID", "value": "4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e01" } } }],
                "emergency_override": false }],
            "emergency_override": true
        }]
    });
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(access_with(&settings.to_string()), "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("settings.value.directives.0.covers.0.0.kind", "objects")
        .equals(
            "settings.value.directives.0.covers.0.0.values.0",
            "Admission note",
        )
        .equals("settings.value.directives.0.covers.0.1.kind", "recorded")
        .equals(
            "settings.value.directives.0.except.0.names.0.0.kind",
            "party",
        );
}

/// The code system of the invented category map.
const CATEGORIES: &str = "urn:example:categories";

/// Mounts the CDR's category map and its access policy with one classification.
async fn serve_categories(viewer: &Viewer) {
    let extensions = "/ferroehr/rest/extensions/v1";
    let answer = |body: serde_json::Value| ResponseTemplate::new(200).set_body_json(body);
    let term = |system: &str, code: &str| {
        json!({ "_type": "DV_CODED_TEXT", "value": code, "defining_code": {
            "_type": "CODE_PHRASE", "code_string": code,
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": system } } })
    };
    Mock::given(method("GET"))
        .and(path(format!("{extensions}/access/categories")))
        .respond_with(answer(json!({
            "version": 1, "source": "declared", "unmapped_templates": [],
            "categories": [
                { "system": CATEGORIES, "code": "Laboratory-Reports", "templates": ["lab.v1"],
                  "archetypes": [], "stored_templates": ["lab.v1"] },
                { "system": CATEGORIES, "code": "Medical-Imaging", "templates": [],
                  "archetypes": [], "stored_templates": [] },
            ],
        })))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{extensions}/admin/access_policy")))
        .respond_with(answer(json!({
            "_type": "ACCESS_POLICY",
            "name": { "_type": "DV_TEXT", "value": "Example policy" },
            "archetype_node_id": "openEHR-EHR-ACCESS_POLICY.controller.v1",
            "controller": { "_type": "PARTY_REF", "namespace": "demographic", "type": "ORGANISATION",
                "id": { "_type": "HIER_OBJECT_ID", "value": "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f01" } },
            "classifications": [{
                "_type": "ACCESS_CLASSIFICATION",
                "name": { "_type": "DV_TEXT", "value": "Mental health" },
                "archetype_node_id": "at0002",
                "data": { "_type": "ACCESS_DATA_SCOPE", "templates": ["notes.v1"] },
                "sensitivities": [term("HL7_Confidentiality", "V")],
            }],
            "care_relationship_required": true,
            "purpose_required": false,
        })))
        .with_priority(10)
        .mount(&viewer.cdr)
        .await;
}

/// Mounts a coverage read that answers `each`.
async fn serve_coverage(viewer: &Viewer, each: &[u64]) {
    Mock::given(method("POST"))
        .and(path(format!("{}/coverage", access_path())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "compositions": 12, "each": each, "together": 4,
        })))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_edit_page_offers_each_category_and_sensitivity_with_what_it_covers_now() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    serve_categories(&viewer).await;
    serve_coverage(&viewer, &[4, 0, 1]).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access/edit"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("data.state", "read")
        .has_count("data.value.categories", 2)
        .equals(
            "data.value.categories.0.id",
            format!("{CATEGORIES}|Laboratory-Reports"),
        )
        .equals("data.value.categories.0.held", 4)
        .equals("data.value.categories.0.mapped", true)
        .equals("data.value.categories.1.held", 0)
        .equals("data.value.categories.1.mapped", false)
        .has_count("data.value.sensitivities", 1)
        .equals("data.value.sensitivities.0.name", "Mental health")
        .equals("data.value.sensitivities.0.held", 1);
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    let asked = received
        .iter()
        .find(|request| request.url.path().ends_with("/coverage"))
        .expect("the coverage read");
    let asked: serde_json::Value = serde_json::from_slice(&asked.body).expect("JSON");
    assert_eq!(
        "Medical-Imaging",
        asked["scopes"][1]["categories"][0]["defining_code"]["code_string"]
    );
    assert_eq!(
        "V",
        asked["scopes"][2]["sensitivities"][0]["defining_code"]["code_string"]
    );
}

#[tokio::test]
async fn a_policy_the_user_may_not_read_offers_no_sensitivity() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    Mock::given(method("GET"))
        .and(path("/ferroehr/rest/extensions/v1/admin/access_policy"))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    serve_categories(&viewer).await;
    serve_coverage(&viewer, &[4, 0]).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/access/edit"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("data.value.categories", 2)
        .has_count("data.value.sensitivities", 0);
}

/// A restriction of the invented record on the scope `scope`.
fn restricting(scope: serde_json::Value) -> Edit {
    let mut row = added("restriction", "deny");
    row.scope = scope;
    Edit {
        version: VERSION,
        directives: vec![row],
        reason: "Patient asked",
    }
}

#[tokio::test]
async fn a_category_is_written_by_its_code_and_a_warning_of_the_cdr_is_told() {
    for (warned, notice) in [
        (None, "accessSaved"),
        (Some("directives[0]"), "accessSavedCoversNone"),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_current(&viewer).await;
        serve_categories(&viewer).await;
        let saved = ResponseTemplate::new(204);
        Mock::given(method("PUT"))
            .and(path(access_path()))
            .and(body_string_contains(CATEGORIES))
            .and(body_string_contains("Laboratory-Reports"))
            .respond_with(match warned {
                Some(named) => saved.insert_header("covers-nothing", named),
                None => saved,
            })
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        let edit = restricting(json!({
            "covers": "categories",
            "categories": [format!("{CATEGORIES}|Laboratory-Reports")],
        }));
        let answer = put(&viewer, &session, &edit).await;
        answer.assert_redirect_to(format!("/patients/{EHR}/access"));
        answer.assert_session_has("notice", notice);
    }
}

#[tokio::test]
async fn a_category_the_cdr_does_not_name_is_refused_on_the_form() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    serve_categories(&viewer).await;
    for (scope, message) in [
        (
            json!({ "covers": "categories", "categories": ["urn:example:categories|Mental-Health"] }),
            "gone",
        ),
        (
            json!({ "covers": "sensitivities", "sensitivities": ["HL7_Confidentiality|R"] }),
            "gone",
        ),
        (
            json!({ "covers": "categories", "categories": [] }),
            "covers",
        ),
    ] {
        put(&viewer, &session, &restricting(scope))
            .await
            .assert_invalid_messages(&[("directives", message)]);
    }
}
