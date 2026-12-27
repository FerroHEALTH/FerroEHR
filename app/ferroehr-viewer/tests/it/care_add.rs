// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Adding a care relationship over a `wiremock` CDR: the search for a carer
//! and a provider, the care roles the terminology server lists, and the
//! contribution that commits the relationship.

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::care::{CONTRIBUTION, PERSON, serve_person};
use crate::support::{SESSION_COOKIE, Viewer, fixture, sign_in_account};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The access policy at the CDR.
const POLICY: &str = "/ferroehr/rest/extensions/v1/admin/access_policy";

/// The AQL endpoint at the CDR.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// The invented carer, a `GROUP`.
const CARER: &str = "1f00aa00-0000-4000-8000-000000000002";

/// The invented provider, an `ORGANISATION`.
const PROVIDER: &str = "1f00aa00-0000-4000-8000-000000000001";

/// A `200` answer carrying the fixture `name`.
fn answer(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(fixture(name).expect("a fixture"), "application/json")
}

/// Mounts the record's status, which refers to the subject, and the `PERSON`
/// the subject is.
async fn serve_status(viewer: &Viewer) {
    serve_person(viewer).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(answer("ehr-status.json"))
        .mount(&viewer.cdr)
        .await;
}

/// The sheet's fields for a relationship from `from` until `until`.
fn form(from: &'static str, until: &'static str) -> [(&'static str, &'static str); 8] {
    [
        ("carer", CARER),
        ("kind", "GROUP"),
        ("role", "CON"),
        ("roleText", "consultant"),
        ("roleTerminology", "HL7_ParticipationType"),
        ("provider", PROVIDER),
        ("from", from),
        ("until", until),
    ]
}

#[tokio::test]
async fn a_relationship_is_added_to_the_person_the_subject_is() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    Mock::given(method("POST"))
        .and(path(CONTRIBUTION))
        .and(body_string_contains(CARER))
        .and(body_string_contains(PROVIDER))
        .and(body_string_contains(r#""code_string":"CON""#))
        .and(body_string_contains(r#""value":"2026-12-18""#))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/care"))
        .header("referer", format!("http://localhost/patients/{EHR}/care"))
        .form(form("2026-12-18", ""))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/care"));
    let written = viewer
        .cdr
        .received_requests()
        .await
        .expect("the requests are recorded")
        .into_iter()
        .find(|request| request.method.as_str() == "POST" && request.url.path() == CONTRIBUTION)
        .expect("the write");
    let body = String::from_utf8(written.body).expect("a text body");
    assert!(
        !body.contains("SYN-000-4821"),
        "the body holds no subject id"
    );
    let sent: Sent = serde_json::from_str(&body).expect("a contribution");
    let [version] = sent.versions.as_slice() else {
        panic!("one version: {body}");
    };
    assert_eq!(
        version.commit_audit.change_type.defining_code.code_string,
        "249"
    );
    assert_eq!(version.lifecycle_state.defining_code.code_string, "532");
    assert_eq!(version.data.source.r#type, "PERSON");
    assert!(
        matches!(&version.data.source.id, ObjectId::HierObjectId(id) if id.value() == PERSON),
        "the source is the PERSON: {body}"
    );
}

/// The CDR refuses an account's user name beside the `PERSON` it knows the caller
/// as, so the account states that party (#8451).
#[tokio::test]
async fn an_account_bound_to_a_person_adds_a_relationship_as_that_person() {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    let session = sign_in_account(&viewer, crate::compose::PERSON)
        .await
        .expect("the account signs in");
    serve_status(&viewer).await;
    Mock::given(method("POST"))
        .and(path(CONTRIBUTION))
        .and(body_string_contains(r#""name":"Dr. Synthetic User""#))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/care"))
        .header("referer", format!("http://localhost/patients/{EHR}/care"))
        .form(form("2026-12-18", ""))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/care"));
}

/// What a case reads of the contribution sent.
#[derive(serde::Deserialize)]
struct Sent {
    versions: Vec<Version>,
}

/// Its version.
#[derive(serde::Deserialize)]
struct Version {
    commit_audit: Audit,
    lifecycle_state: DvCodedText,
    data: PartyRelationship,
}

/// The version's audit.
#[derive(serde::Deserialize)]
struct Audit {
    change_type: DvCodedText,
}

/// The CDR takes a relationship for a `PERSON` it holds alone.
#[tokio::test]
async fn a_subject_nobody_at_the_cdr_is_gets_no_relationship() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(r#"{"q":"","rows":[]}"#, "application/json"),
        )
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    serve_status(&viewer).await;
    viewer
        .app
        .post(format!("/patients/{EHR}/care"))
        .header("referer", format!("http://localhost/patients/{EHR}/care"))
        .form(form("2026-12-18", ""))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("subject", "subject")]);
}

#[tokio::test]
async fn a_last_day_before_the_first_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .post(format!("/patients/{EHR}/care"))
        .header("referer", format!("http://localhost/patients/{EHR}/care"))
        .form(form("2026-12-18", "2026-12-17"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("until", "until")]);
}

#[tokio::test]
async fn a_relationship_without_a_carer_a_role_or_a_provider_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .post(format!("/patients/{EHR}/care"))
        .header("referer", format!("http://localhost/patients/{EHR}/care"))
        .form([("from", "2026-12-18")])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[
            ("carer", "carer"),
            ("role", "role"),
            ("provider", "provider"),
        ]);
}

#[tokio::test]
async fn the_empty_sheet_names_each_field_to_choose() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .post(format!("/patients/{EHR}/care"))
        .header("referer", format!("http://localhost/patients/{EHR}/care"))
        .json(BTreeMap::from([
            ("carer", ""),
            ("kind", ""),
            ("role", ""),
            ("roleText", ""),
            ("roleTerminology", ""),
            ("provider", ""),
            ("from", "2026-12-18"),
            ("until", ""),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[
            ("carer", "carer"),
            ("role", "role"),
            ("provider", "provider"),
        ]);
}

#[tokio::test]
async fn a_refusal_of_the_cdr_comes_back_as_its_status() {
    for (status, code) in [(403, "forbidden:403"), (422, "refused:422")] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_status(&viewer).await;
        Mock::given(method("POST"))
            .and(path(CONTRIBUTION))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        viewer
            .app
            .post(format!("/patients/{EHR}/care"))
            .header("referer", format!("http://localhost/patients/{EHR}/care"))
            .form(form("2026-12-18", "2027-01-31"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[("cdr", code)]);
    }
}

#[tokio::test]
async fn a_period_the_policy_refuses_comes_back_at_its_last_day() {
    for (until, expected) in [("", "untilNeeded"), ("2028-12-31", "untilRefused")] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_status(&viewer).await;
        Mock::given(method("POST"))
            .and(path(CONTRIBUTION))
            .and(header("prefer", "return=representation"))
            .respond_with(ResponseTemplate::new(422).set_body_raw(
                r#"{"type":"about:blank","status":422,"errors":[{"path":"/time_validity","detail":"refused"}]}"#,
                "application/problem+json",
            ))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        viewer
            .app
            .post(format!("/patients/{EHR}/care"))
            .header("referer", format!("http://localhost/patients/{EHR}/care"))
            .form(form("2026-12-18", until))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[("until", expected)]);
    }
}

/// Mounts the expansion of HL7's value set of participation types at the
/// terminology server (FHIR R4B `ValueSet/$expand`).
async fn serve_roles(viewer: &Viewer) {
    let expansion = include_str!("../fixtures/terminology/care-roles.json");
    Mock::given(method("POST"))
        .and(path("/r4b/ValueSet/$expand"))
        .and(body_string_contains(
            "http://terminology.hl7.org/ValueSet/v3-ParticipationType",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(expansion, "application/fhir+json"))
        .expect(1)
        .mount(&viewer.terminology)
        .await;
}

#[tokio::test]
async fn an_empty_sheet_goes_back_to_the_page_it_names_and_to_no_other_origin() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let care = format!("/patients/{EHR}/care");
    for (page, back) in [
        (care.as_str(), care.as_str()),
        ("https://elsewhere.example.org/", "/"),
        ("//elsewhere.example.org/", "/"),
    ] {
        viewer
            .app
            .post(&care)
            .header("console-page", page)
            .form([("from", "2026-12-18")])
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_redirect_to(back);
    }
}

#[tokio::test]
async fn the_care_roles_are_hl7s_when_no_policy_can_be_read() {
    for status in [403, 404] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        Mock::given(method("GET"))
            .and(path(POLICY))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        serve_roles(&viewer).await;
        let roles = viewer
            .app
            .get("/care-roles")
            .cookie(SESSION_COOKIE, &session)
            .await;
        roles.assert_ok();
        assert!(
            roles.text().contains(
                r#"{"text":"consultant","code":"CON","terminology":"HL7_ParticipationType"}"#
            ),
            "{}",
            roles.text()
        );
        assert!(roles.text().contains(r#""failure":null"#));
        assert!(
            !roles.text().contains("_ParticipationAncillary"),
            "a member kept for navigation is no role"
        );
        assert!(
            roles
                .text()
                .contains(r#""set":"http://terminology.hl7.org/ValueSet/v3-ParticipationType""#),
            "{}",
            roles.text()
        );
    }
}

#[tokio::test]
async fn a_policy_read_that_fails_offers_no_roles_and_names_the_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(POLICY))
        .respond_with(ResponseTemplate::new(500))
        .mount(&viewer.cdr)
        .await;
    let roles = viewer
        .app
        .get("/care-roles")
        .cookie(SESSION_COOKIE, &session)
        .await;
    roles.assert_ok();
    assert!(roles.text().contains(r#""roles":[]"#), "{}", roles.text());
    assert!(roles.text().contains(r#""set":null"#), "{}", roles.text());
    assert!(roles.text().contains(r#""status":500"#), "{}", roles.text());
}

#[tokio::test]
async fn a_value_set_the_server_does_not_hold_is_named_with_the_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(POLICY))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let roles = viewer
        .app
        .get("/care-roles")
        .cookie(SESSION_COOKIE, &session)
        .await;
    roles.assert_ok();
    let text = roles.text();
    assert!(text.contains(r#""roles":[]"#), "{text}");
    assert!(
        text.contains(r#""set":"http://terminology.hl7.org/ValueSet/v3-ParticipationType""#),
        "{text}"
    );
    assert!(text.contains(r#""status":404"#), "{text}");
}

#[tokio::test]
async fn a_carer_is_sought_by_its_term_among_people_groups_and_organisations() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_status(&viewer).await;
    for kind in ["PERSON", "GROUP", "ORGANISATION"] {
        Mock::given(method("POST"))
            .and(path(AQL))
            .and(body_string_contains(format!("{kind} p")))
            .and(body_string_contains("Ward"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(r#"{"columns":[],"rows":[]}"#, "application/json"),
            )
            .expect(1)
            .mount(&viewer.cdr)
            .await;
    }
    let offers = viewer
        .app
        .post(format!("/patients/{EHR}/care/offers"))
        .form([("q", " Ward "), ("sought", "carer")])
        .cookie(SESSION_COOKIE, &session)
        .await;
    offers.assert_ok();
    assert!(
        offers.text().contains(r#""failure":null"#),
        "{}",
        offers.text()
    );
}

#[tokio::test]
async fn a_search_the_cdr_refuses_names_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let offers = viewer
        .app
        .post(format!("/patients/{EHR}/care/offers"))
        .form([("q", "Ward"), ("sought", "provider")])
        .cookie(SESSION_COOKIE, &session)
        .await;
    offers.assert_ok();
    assert!(
        offers.text().contains(r#""status":403"#),
        "{}",
        offers.text()
    );
}

/// A relationship that does not say when it ends is refused; an empty last day
/// leaves it open (#8309).
#[tokio::test]
async fn a_relationship_that_leaves_the_last_day_out_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let posted: Vec<_> = form("2026-12-18", "")
        .into_iter()
        .filter(|(name, _)| *name != "until")
        .collect();
    viewer
        .app
        .post(format!("/patients/{EHR}/care"))
        .header("referer", format!("http://localhost/patients/{EHR}/care"))
        .form(posted)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid(&["until"]);
}
