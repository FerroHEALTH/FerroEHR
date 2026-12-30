// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's access settings over a `wiremock` CDR: the page reads the
//! current `EHR_ACCESS` and its revision history from the CDR's extension
//! routes and draws the directives of its `ACCESS_DIRECTIVE_SETTINGS`, and a
//! save commits the next version as a contribution.

use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::common::UpdateAudit;
use openehr_its::rest::generated::ehr::NewContribution;
use openehr_rm::draft::access_control::access_control::access_directive_settings::AccessDirectiveSettings;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use openehr_term::codes::VersionLifecycleState;
use serde::Serialize;
use serde_json::value::RawValue;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The `EHR_ACCESS` of the invented EHR at the CDR.
fn access_path() -> String {
    format!("/ferroehr/rest/extensions/v1/ehr/{EHR}/ehr_access")
}

/// Where the CDR takes a contribution to the invented EHR.
fn contribution_path() -> String {
    format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/contribution")
}

/// The one contribution `viewer` sent the CDR.
async fn contributed(viewer: &Viewer) -> NewContribution<EhrAccess> {
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    let sent = received
        .iter()
        .find(|request| request.url.path() == contribution_path())
        .expect("the contribution");
    serde_json::from_slice(&sent.body).expect("a contribution of an EHR_ACCESS")
}

/// The settings the fixture holds.
fn held() -> EhrAccess {
    openehr_its::json::from_canonical_json(&fixture("ehr-access.json").expect("a fixture"))
        .expect("the fixture is an EHR_ACCESS")
}

/// Mounts the record's reads and the revision history of its settings, whose
/// version is [`held`].
async fn serve_access(viewer: &Viewer) {
    serve_access_of(viewer, &held()).await;
}

/// [`serve_access`] with a version that holds `access`.
async fn serve_access_of(viewer: &Viewer, access: &EhrAccess) {
    viewer.serve_record().await.expect("the record's reads");
    viewer
        .serve_access_version(VERSION, VersionLifecycleState::Complete, access)
        .await;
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
        .equals("settings.value.marking", Option::<String>::None)
        .has_count("settings.value.exclusions", 0)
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
async fn a_directive_says_its_operations_and_its_exceptions_and_the_settings_what_they_hold_beside()
{
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_access(&viewer).await;
    let term = |rubric: &str, code: &str| {
        format!(
            r#"{{"_type":"DV_CODED_TEXT","value":"{rubric}","defining_code":{{"_type":"CODE_PHRASE","terminology_id":{{"_type":"TERMINOLOGY_ID","value":"example"}},"code_string":"{code}"}}}}"#
        )
    };
    let directive = |name: &str, effect: &str, set: &str| {
        format!(
            r#"{{"_type":"ACCESS_DIRECTIVE","name":{{"_type":"DV_TEXT","value":"{name}"}},"archetype_node_id":"at0001","kind":{},"effect":{},"emergency_override":false{set}}}"#,
            term("restriction", "restriction"),
            term(effect, effect)
        )
    };
    let except = directive(
        "Except the GP",
        "permit",
        &format!(
            r#","applies_to":[{{"_type":"ACCESS_ACTOR_SCOPE","role":{}}}]"#,
            term("general practitioner", "gp")
        ),
    );
    let deny = directive(
        "No export",
        "deny",
        &format!(
            r#","operations":[{}],"legal_grounds":[{}],"exceptions":[{except}]"#,
            term("export", "export"),
            term("Example Act", "s12")
        ),
    );
    let access = access_with(&format!(
        r#"{{"_type":"ACCESS_DIRECTIVE_SETTINGS","default_access":{},"marking":{{"_type":"CONFIDENTIALITY_MARKING","confidentiality":{},"set_by":{{"_type":"PARTY_IDENTIFIED","name":"Example Hospital"}},"set_at":{{"_type":"DV_DATE_TIME","value":"2026-12-01T00:00:00Z"}}}},"exclusions":[{deny}],"gate_keepers":[{{"_type":"PARTY_IDENTIFIED","name":"Dr Pat Example"}}],"directives":[{deny}]}}"#,
        term("open", "open"),
        term("restricted", "R")
    ));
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
    page.assert_ok();
    page.assert_inertia()
        .equals("settings.value.directives.0.operations", ["export"])
        .equals("settings.value.directives.0.undrawn", ["legal_grounds"])
        .equals(
            "settings.value.directives.0.exceptions.0.names.0.0.values.0",
            "general practitioner",
        )
        .equals("settings.value.marking.level", "R")
        .equals("settings.value.marking.by", "Example Hospital")
        .equals("settings.value.exclusions.0.operations", ["export"])
        .equals("settings.value.undrawn", ["gate_keepers"]);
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
    from: Option<&'static str>,
    until: Option<&'static str>,
    emergency: bool,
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
    Mock::given(method("POST"))
        .and(path(contribution_path()))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(201))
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

    let sent = contributed(&viewer).await;
    let version = &sent.versions[0];
    let replaced = version
        .preceding_version_uid
        .as_ref()
        .expect("a version id");
    assert_eq!(replaced.value(), VERSION);
    assert_eq!(version.lifecycle_state.defining_code.code_string, "532");
    let UpdateAudit::UpdateAudit(audit) = &version.commit_audit else {
        panic!("an audit");
    };
    assert_eq!(audit.change_type.defining_code.code_string, "251");
    assert_eq!(
        audit.description.as_ref().map(text_of),
        Some("Patient asked on the phone")
    );
    let access = version.data.as_ref().expect("an EHR_ACCESS");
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
    let stored = fixture("ehr-access.json").expect("a fixture");
    let plain = r#"{ "_type": "DV_TEXT", "value": "No research use" }"#;
    assert!(stored.contains(plain), "the fixture holds the plain name");
    let coded = stored.replace(
        plain,
        r#"{ "_type": "DV_CODED_TEXT", "value": "No research use", "defining_code": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" }, "code_string": "at0009" } }"#,
    );
    let coded = openehr_its::json::from_canonical_json(&coded).expect("an EHR_ACCESS");
    serve_access_of(&viewer, &coded).await;
    Mock::given(method("POST"))
        .and(path(contribution_path()))
        .respond_with(ResponseTemplate::new(201))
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
    let sent = contributed(&viewer).await;
    let access = sent.versions[0].data.as_ref().expect("an EHR_ACCESS");
    assert!(openehr_its::json::to_canonical_json(access).contains("at0009"));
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
    for (row, field, message) in [
        (added("restriction", "permit"), "directives", "effect"),
        (
            added("controller_rule", "deny"),
            "directives.0.kind",
            "kind",
        ),
        (added("consent", "allow"), "directives.0.effect", "effect"),
        (backwards, "directives", "period"),
        (kept(7, "Gone", false), "directives", "kept"),
    ] {
        let edit = Edit {
            version: VERSION,
            directives: vec![row],
            reason: "Patient asked",
        };
        put(&viewer, &session, &edit)
            .await
            .assert_invalid_messages(&[(field, message)]);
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
async fn a_stored_directive_two_rows_keep_is_refused_on_both() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    let twice = Edit {
        version: VERSION,
        directives: vec![
            kept(0, "Mental health notes hidden", true),
            added("consent", "permit"),
            kept(0, "Hidden again", true),
        ],
        reason: "Patient asked",
    };
    put(&viewer, &session, &twice)
        .await
        .assert_invalid_messages(&[("directives.0.kept", "kept"), ("directives.2.kept", "kept")]);
}

#[tokio::test]
async fn a_newer_version_of_the_settings_keeps_the_input_and_says_so() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    Mock::given(method("POST"))
        .and(path(contribution_path()))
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
    Mock::given(method("POST"))
        .and(path(contribution_path()))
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
    let other = access_with(r#"{ "_type": "EXAMPLE_SCHEME", "rules": [] }"#);
    let other = openehr_its::json::from_canonical_json(&other).expect("an EHR_ACCESS");
    serve_access_of(&viewer, &other).await;
    let edit = Edit {
        version: VERSION,
        directives: Vec::new(),
        reason: "Patient asked",
    };
    put(&viewer, &session, &edit)
        .await
        .assert_invalid_messages(&[("scheme", "other")]);
}

/// Settings that name no directive restrict nothing, so a save that leaves the
/// directives out, or the period of one it adds, is refused (#8309).
#[tokio::test]
async fn a_save_that_leaves_the_directives_or_a_period_out_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer).await;
    Mock::given(method("POST"))
        .and(path(contribution_path()))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let without = format!(r#"{{"version":"{VERSION}","reason":"Example"}}"#);
    let open_ended = format!(
        r#"{{"version":"{VERSION}","reason":"Example","directives":[{{"name":"Added",
            "kind":"consent","effect":"permit","from":null,"emergency":false}}]}}"#
    );
    for form in [without, open_ended] {
        let form: Box<RawValue> = RawValue::from_string(form).expect("JSON");
        viewer
            .app
            .put(format!("/patients/{EHR}/access"))
            .header(
                "referer",
                format!("http://localhost/patients/{EHR}/access/edit"),
            )
            .json(&form)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid(&["directives"]);
    }
}

/// Mounts the settings as the CDR shows them to their person while its query
/// gives no row of them: the read of the record alone answers, with `current`.
async fn serve_unqueried(viewer: &Viewer, current: String) {
    viewer.serve_record().await.expect("the record's reads");
    viewer
        .serve_queried(&["CONTAINS EHR_ACCESS a"], r#"{"q":"","rows":[]}"#)
        .await;
    Mock::given(method("GET"))
        .and(path(access_path()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(current, "application/json"))
        .mount(&viewer.cdr)
        .await;
}

/// A consent is as easy to withdraw as to give (GDPR Art. 7(3)): the person
/// withdraws it in settings the query does not show them, as the CDR takes it.
#[tokio::test]
async fn a_directive_is_withdrawn_in_settings_the_query_does_not_show() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_unqueried(&viewer, fixture("ehr-access.json").expect("a fixture")).await;
    Mock::given(method("POST"))
        .and(path(contribution_path()))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let edit = Edit {
        version: VERSION,
        directives: vec![kept(0, "Mental health notes hidden", true)],
        reason: "Patient withdrew the others",
    };
    put(&viewer, &session, &edit)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/access"));
    let sent = contributed(&viewer).await;
    let version = &sent.versions[0];
    let replaced = version
        .preceding_version_uid
        .as_ref()
        .expect("a version id");
    assert_eq!(replaced.value(), VERSION);
    assert_eq!(version.lifecycle_state.defining_code.code_string, "532");
    let access = version.data.as_ref().expect("an EHR_ACCESS");
    let access = openehr_its::json::to_canonical_json(access);
    assert!(access.contains("Mental health notes hidden"), "{access}");
    for withdrawn in ["No research use", "GP Lou may read everything"] {
        assert!(!access.contains(withdrawn), "{withdrawn}: {access}");
    }
}

/// The current settings are never taken for the version the form was drawn
/// from, so a directive's position never names one of another version.
#[tokio::test]
async fn newer_settings_the_query_does_not_show_are_a_newer_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let current = fixture("ehr-access.json").expect("a fixture");
    let newer = VERSION.replace("::2", "::3");
    assert!(current.contains(VERSION), "the fixture holds the version");
    serve_unqueried(&viewer, current.replace(VERSION, &newer)).await;
    Mock::given(method("POST"))
        .and(path(contribution_path()))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    let edit = Edit {
        version: VERSION,
        directives: Vec::new(),
        reason: "Patient asked",
    };
    put(&viewer, &session, &edit)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}
