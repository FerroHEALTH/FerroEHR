// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One care relationship over a `wiremock` CDR: its page, its change, its
//! end and its removal, each write a contribution of one version that names
//! the one the page was drawn from.

#![expect(
    clippy::disallowed_types,
    reason = "the CDR's answers are built from the canonical JSON fixtures"
)]

use laravel::testing::MakesHttpRequests as _;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_term::codes::VersionLifecycleState;
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::care::{CONTRIBUTION, serve_care};
use crate::relationship_state::{Stored, serve_state_of};
use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The first listed relationship and its current version.
const UID: &str = "1e5f2a96-3b7c-4d8e-9f01-a2b3c4d5e6f7";
const VERSION: &str = "1e5f2a96-3b7c-4d8e-9f01-a2b3c4d5e6f7::example.cdr::1";

/// The value of the first relationship's care role.
const CODE: &str = r#""value": "Attending physician""#;

/// A mapping of that role, which no form shows.
const MAPPINGS: &str = r#""mappings": [{"_type": "TERM_MAPPING", "match": "=", "target": {
    "_type": "CODE_PHRASE", "code_string": "405279007",
    "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "SNOMED-CT"}}}]"#;

/// The relationship's page.
fn page() -> String {
    format!("/patients/{EHR}/care/{UID}")
}

/// A `200` answer carrying the fixture `name`.
fn answer(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(fixture(name).expect("a fixture"), "application/json")
}

/// The relationships as the CDR holds them, the first one's role with a
/// mapping no form shows.
fn listed() -> String {
    fixture("care-relationships.json")
        .expect("a fixture")
        .replacen(CODE, &format!("{CODE}, {MAPPINGS}"), 1)
}

/// The first of [`listed`].
fn stored() -> PartyRelationship {
    let mut listed: Vec<PartyRelationship> =
        serde_json::from_str(&listed()).expect("the relationships");
    listed.remove(0)
}

/// A viewer whose CDR holds the record and [`stored`], and the session of a
/// signed-in user.
async fn viewer() -> (Viewer, String) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(answer("ehr-status.json"))
        .mount(&viewer.cdr)
        .await;
    let relationships: Value = serde_json::from_str(&listed()).expect("the relationships");
    serve_care(&viewer, &relationships).await;
    serve_state_of(
        &viewer,
        Stored::Care,
        VersionLifecycleState::Complete,
        &stored(),
    )
    .await;
    (viewer, session)
}

/// The change types of a modification and a deletion (openEHR terminology).
const MODIFICATION: &str = "251";
const DELETED: &str = "523";

/// Answers a write of the change type `change` over [`VERSION`] with `status`.
async fn write(viewer: &Viewer, change: &str, status: u16) {
    let change = json!({ "change_type": { "defining_code": { "code_string": change } } });
    Mock::given(method("POST"))
        .and(path(CONTRIBUTION))
        .and(body_partial_json(json!({ "audit": change, "versions": [{
            "preceding_version_uid": { "value": VERSION }, "commit_audit": change
        }] })))
        .respond_with(ResponseTemplate::new(status))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

/// The relationship in the one contribution the CDR received.
async fn sent_to(viewer: &Viewer) -> PartyRelationship {
    let sent = viewer
        .cdr
        .received_requests()
        .await
        .expect("the requests are recorded")
        .into_iter()
        .find(|request| request.url.path() == CONTRIBUTION)
        .expect("the write");
    let mut sent: Value = serde_json::from_slice(&sent.body).expect("a contribution");
    let data = sent["versions"][0]["data"].take();
    assert_eq!(data["_type"], "PARTY_RELATIONSHIP");
    serde_json::from_value(data).expect("a PARTY_RELATIONSHIP")
}

/// The sheet's fields as they stand untouched.
fn untouched() -> Vec<(&'static str, &'static str)> {
    vec![
        ("version", VERSION),
        ("role", "ATND"),
        ("roleText", "Attending physician"),
        ("roleTerminology", "HL7_ParticipationType"),
        ("from", "2026-12-16"),
        ("until", ""),
    ]
}

#[tokio::test]
async fn the_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer.app.get(page()).await.assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_draws_the_relationship_with_its_versions() {
    let (viewer, session) = viewer().await;
    Mock::given(method("GET"))
        .and(path(
            "/ferroehr/rest/openehr/v1/demographic/person/4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e01",
        ))
        .respond_with(answer("carer-person.json"))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/demographic/versioned_party_relationship/{UID}/revision_history"
        )))
        .respond_with(answer("care-relationship-history.json"))
        .mount(&viewer.cdr)
        .await;
    let drawn = viewer
        .app
        .get(page())
        .cookie(SESSION_COOKIE, &session)
        .await;
    drawn.assert_ok();
    drawn
        .assert_inertia()
        .component("Record/CareRelationship")
        .equals("relationship.value.uid", VERSION)
        .equals("relationship.value.carer.state", "read")
        .equals("relationship.value.role.code", "ATND")
        .equals("relationship.value.terminology", "HL7_ParticipationType")
        .equals("relationship.value.fromDay", "2026-12-16")
        .equals("relationship.value.untilDay", None::<u8>)
        .equals("relationship.value.provider.id", "example-hospital")
        .equals("revisions.value.0.number", 1);
}

#[tokio::test]
async fn a_relationship_the_subject_does_not_have_is_not_found() {
    let (viewer, session) = viewer().await;
    viewer
        .app
        .get(format!(
            "/patients/{EHR}/care/99999999-0000-4000-8000-000000000001"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_sheet_saved_untouched_sends_the_relationship_as_it_was_read() {
    let (viewer, session) = viewer().await;
    write(&viewer, MODIFICATION, 201).await;
    viewer
        .app
        .put(page())
        .header("referer", format!("http://localhost{}", page()))
        .form(untouched())
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(page());
    assert_eq!(stored(), sent_to(&viewer).await);
}

#[tokio::test]
async fn a_new_last_day_changes_the_period_alone() {
    let (viewer, session) = viewer().await;
    write(&viewer, MODIFICATION, 201).await;
    let mut form = untouched();
    form.retain(|(name, _)| *name != "until");
    form.push(("until", "2027-01-31"));
    viewer
        .app
        .put(page())
        .header("referer", format!("http://localhost{}", page()))
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(page());
    let mut expected = stored();
    let period: DvInterval<DvDate> = serde_json::from_str(
        r#"{"_type": "DV_INTERVAL", "lower": {"_type": "DV_DATE", "value": "2026-12-16"},
            "upper": {"_type": "DV_DATE", "value": "2027-01-31"}, "lower_unbounded": false,
            "upper_unbounded": false, "lower_included": true, "upper_included": true}"#,
    )
    .expect("a period");
    expected.time_validity = Some(Box::new(period));
    assert_eq!(expected, sent_to(&viewer).await);
}

#[tokio::test]
async fn a_last_day_before_the_first_is_refused_before_the_cdr() {
    let (viewer, session) = viewer().await;
    let mut form = untouched();
    form.retain(|(name, _)| *name != "until");
    form.push(("until", "2026-12-15"));
    viewer
        .app
        .put(page())
        .header("referer", format!("http://localhost{}", page()))
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("until", "until")]);
}

#[tokio::test]
async fn an_end_closes_the_period_before_today() {
    let (viewer, session) = viewer().await;
    write(&viewer, MODIFICATION, 201).await;
    viewer
        .app
        .post(format!("{}/end", page()))
        .header("referer", format!("http://localhost{}", page()))
        .form([("version", VERSION)])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(page());
    let sent = sent_to(&viewer).await;
    let mut expected = stored();
    let period = sent.time_validity.clone().expect("a period");
    assert!(!period.upper_included, "today is left out");
    assert!(period.upper.is_some() && !period.upper_unbounded);
    expected.time_validity.clone_from(&sent.time_validity);
    assert_eq!(expected, sent);
}

/// Ends the relationship at the moment `now` and answers the body sent.
async fn ended_at(now: &str) -> PartyRelationship {
    let (viewer, session) = viewer().await;
    write(&viewer, MODIFICATION, 201).await;
    let now: jiff::Timestamp = now.parse().expect("a moment");
    viewer.app.travel_to(now);
    viewer
        .app
        .post(format!("{}/end", page()))
        .header("referer", format!("http://localhost{}", page()))
        .form([("version", VERSION)])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(page());
    sent_to(&viewer).await
}

/// The first day of the period of `relationship`, the first day it no longer
/// holds, and whether that day still belongs to it.
fn bounds(relationship: &PartyRelationship) -> (Option<&str>, Option<&str>, bool) {
    let period = relationship.time_validity.as_deref().expect("a period");
    (
        period.lower.as_ref().map(|day| day.value.as_str()),
        period.upper.as_ref().map(|day| day.value.as_str()),
        period.upper_included,
    )
}

#[tokio::test]
async fn a_relationship_that_began_today_ends_with_a_period_of_no_day() {
    let sent = ended_at("2026-12-16T10:00:00Z").await;
    assert_eq!(
        (Some("2026-12-16"), Some("2026-12-16"), false),
        bounds(&sent)
    );
}

// NOTE: draft access control package, Care Relationships: the CDR judges the period on the day in
// UTC, so an end written with the site's day would keep the carer in until UTC reaches it.
#[tokio::test]
async fn an_end_names_the_day_in_utc_on_either_side_of_midnight() {
    let amsterdam_past_midnight = ended_at("2026-12-22T23:30:00Z").await;
    assert_eq!(Some("2026-12-22"), bounds(&amsterdam_past_midnight).1);
    let new_york_the_evening_before = ended_at("2026-12-23T01:00:00Z").await;
    assert_eq!(Some("2026-12-23"), bounds(&new_york_the_evening_before).1);
}

/// Draws the page at `now` for the relationship ended on `day`, and answers
/// the state it shows.
async fn state_of(day: &str, now: &str) -> String {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/ehr_status"
        )))
        .respond_with(answer("ehr-status.json"))
        .mount(&viewer.cdr)
        .await;
    let mut ended = stored();
    ended.time_validity = Some(Box::new(DvInterval {
        upper: Some(
            serde_json::from_str(&format!(r#"{{"_type": "DV_DATE", "value": "{day}"}}"#))
                .expect("a DV_DATE"),
        ),
        upper_unbounded: false,
        upper_included: false,
        ..*ended.time_validity.take().expect("a period")
    }));
    serve_care(&viewer, &json!([ended])).await;
    let now: jiff::Timestamp = now.parse().expect("a moment");
    viewer.app.travel_to(now);
    let drawn = viewer
        .app
        .get(page())
        .cookie(SESSION_COOKIE, &session)
        .await;
    drawn.assert_ok();
    let mut state = String::new();
    drawn
        .assert_inertia()
        .satisfies("relationship.value.state", |shown: String| {
            state = shown;
            true
        });
    state
}

#[tokio::test]
async fn a_relationship_is_shown_as_ended_from_the_moment_it_is() {
    assert_eq!(
        "ended",
        state_of("2026-12-22", "2026-12-22T23:30:00Z").await
    );
    assert_eq!(
        "ended",
        state_of("2026-12-16", "2026-12-16T10:00:00Z").await
    );
    assert_eq!("live", state_of("2026-12-23", "2026-12-22T23:30:00Z").await);
}

#[tokio::test]
async fn an_end_the_cdr_refuses_comes_back_as_its_status() {
    let (viewer, session) = viewer().await;
    write(&viewer, MODIFICATION, 422).await;
    viewer
        .app
        .post(format!("{}/end", page()))
        .header("referer", format!("http://localhost{}", page()))
        .form([("version", VERSION)])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "refused:422")]);
}

#[tokio::test]
async fn a_relationship_written_in_error_is_removed() {
    let (viewer, session) = viewer().await;
    write(&viewer, DELETED, 201).await;
    viewer
        .app
        .delete(page())
        .header("referer", format!("http://localhost{}", page()))
        .form([("version", VERSION)])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/care"));
}

#[tokio::test]
async fn a_newer_version_makes_each_write_stale() {
    for (change, end) in [
        (MODIFICATION, false),
        (MODIFICATION, true),
        (DELETED, false),
    ] {
        let (viewer, session) = viewer().await;
        write(&viewer, change, 412).await;
        let request = match (change, end) {
            (DELETED, _) => viewer.app.delete(page()).form([("version", VERSION)]),
            (_, true) => viewer
                .app
                .post(format!("{}/end", page()))
                .form([("version", VERSION)]),
            _ => viewer.app.put(page()).form(untouched()),
        };
        request
            .header("referer", format!("http://localhost{}", page()))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[("version", "stale")]);
    }
}

#[tokio::test]
async fn a_refusal_of_the_cdr_comes_back_as_its_status() {
    let (viewer, session) = viewer().await;
    write(&viewer, MODIFICATION, 403).await;
    viewer
        .app
        .post(format!("{}/end", page()))
        .header("referer", format!("http://localhost{}", page()))
        .form([("version", VERSION)])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn a_refused_period_comes_back_at_its_last_day() {
    for (until, expected) in [("", "untilNeeded"), ("2028-12-31", "untilRefused")] {
        let (viewer, session) = viewer().await;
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
        let mut form = untouched();
        form.retain(|(field, _)| *field != "until");
        form.push(("until", until));
        viewer
            .app
            .put(page())
            .header("referer", format!("http://localhost{}", page()))
            .form(form)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[("until", expected)]);
    }
}

/// A change that leaves a day of the period out is refused, since an empty one
/// opens the period (#8309).
#[tokio::test]
async fn a_change_that_leaves_a_day_out_is_refused() {
    let (viewer, session) = viewer().await;
    for day in ["from", "until"] {
        let mut form = untouched();
        form.retain(|(name, _)| *name != day);
        viewer
            .app
            .put(page())
            .header("referer", format!("http://localhost{}", page()))
            .form(form)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid(&[day]);
    }
}
