// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A membership of a care team over a `wiremock` CDR, read at its versions
//! (`{ext}demographic/versioned_party_relationship`) and written at
//! `{ext}demographic/party_relationship`: its page, a new one, its change and
//! its end, each write naming the version it replaces.

use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_term::codes::VersionLifecycleState;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::relationship_state::{Stored, serve_state_of};
use crate::support::{SESSION_COOKIE, Viewer, fixture, serve_party};

/// The relationships stored on their own.
const RELATIONSHIPS: &str = "/ferroehr/rest/extensions/v1/demographic/party_relationship";

/// Where the CDR serves the versions of the invented membership.
const VERSIONS: &str = "/ferroehr/rest/extensions/v1/demographic/versioned_party_relationship/6f00ff00-0000-4000-8000-000000000001";

/// The invented membership and its current version.
const UID: &str = "6f00ff00-0000-4000-8000-000000000001";
const VERSION: &str = "6f00ff00-0000-4000-8000-000000000001::example.cdr::1";

/// The invented ward, its member and an agent.
const WARD: &str = "1f00aa00-0000-4000-8000-000000000002";
const PHYSICIAN: &str = "1f00aa00-0000-4000-8000-000000000003";
const AGENT: &str = "1f00aa00-0000-4000-8000-000000000010";

/// The membership's page.
fn page() -> String {
    format!("/memberships/{UID}")
}

/// A `200` answer carrying the fixture `name`.
fn answer(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(fixture(name).expect("a fixture"), "application/json")
}

/// A viewer whose CDR answers the membership with the fixture `name`, and
/// the session of a signed-in user.
async fn holding(name: &str) -> (Viewer, String) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_history(&viewer).await;
    serve_state_of(
        &viewer,
        Stored::Membership,
        VersionLifecycleState::Complete,
        &stored(name),
    )
    .await;
    (viewer, session)
}

/// Serves the versions of the membership, of which [`VERSION`] is the last.
async fn serve_history(viewer: &Viewer) {
    Mock::given(method("GET"))
        .and(path(format!("{VERSIONS}/revision_history")))
        .respond_with(answer("membership-history.json"))
        .mount(&viewer.cdr)
        .await;
}

/// Serves each of `parties` by its id.
async fn serve_parties(viewer: &Viewer, parties: &[&str]) -> Result<(), Box<dyn Error>> {
    for uid in parties {
        serve_party(viewer, uid).await?;
    }
    Ok(())
}

/// Answers a write of the membership over [`VERSION`] with `status`.
async fn write(viewer: &Viewer, status: u16) {
    Mock::given(method("PUT"))
        .and(path(format!("{RELATIONSHIPS}/{UID}")))
        .and(header("if-match", format!("\"{VERSION}\"").as_str()))
        .respond_with(ResponseTemplate::new(status))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

/// The relationship of the one request of `verb` to the resource.
async fn sent(viewer: &Viewer, verb: &str) -> PartyRelationship {
    let sent = viewer
        .cdr
        .received_requests()
        .await
        .expect("the requests are recorded")
        .into_iter()
        .find(|request| {
            request.method.as_str() == verb && request.url.path().starts_with(RELATIONSHIPS)
        })
        .expect("the write");
    serde_json::from_slice(&sent.body).expect("a PARTY_RELATIONSHIP")
}

/// The fixture `name` as the CDR holds it.
fn stored(name: &str) -> PartyRelationship {
    serde_json::from_str(&fixture(name).expect("a fixture")).expect("a PARTY_RELATIONSHIP")
}

/// The sheet's fields as they stand untouched, its last day `until`.
fn sheet(until: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![
        ("version", VERSION),
        ("role", "ATND"),
        ("roleText", "Attending physician"),
        ("roleTerminology", "HL7_ParticipationType"),
        ("from", "2026-11-01"),
        ("until", until),
    ]
}

/// Posts a new membership on the page of `at` with `other` at its other end.
async fn added(
    viewer: &Viewer,
    session: &str,
    at: &str,
    other: &str,
) -> laravel::testing::TestResponse {
    viewer
        .app
        .post(format!("/parties/{at}/memberships"))
        .header(
            "referer",
            format!("http://localhost/parties/{at}/relationships"),
        )
        .form([("other", other), ("from", "2026-12-23"), ("until", "")])
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn the_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer.app.get(page()).await.assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_draws_who_is_a_member_of_what_with_its_versions() {
    let (viewer, session) = holding("membership.json").await;
    let page = viewer
        .app
        .get(page())
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Membership")
        .equals("membership.value.version", VERSION)
        .equals("membership.value.member.uid", PHYSICIAN)
        .equals("membership.value.team.uid", WARD)
        .equals("membership.value.role.code", "ATND")
        .equals("membership.value.takesRole", true)
        .equals("membership.value.provisioned", false)
        .has_count("revisions.value", 1);
}

#[tokio::test]
async fn a_relationship_that_is_no_persons_membership_has_no_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    // The CDR holds none of that id.
    viewer
        .app
        .get(page())
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
    let teams = fixture("membership.json")
        .expect("a fixture")
        .replace("\"PERSON\"", "\"GROUP\"");
    let teams: PartyRelationship = serde_json::from_str(&teams).expect("a relationship");
    // A relationship of two groups, and the version that deleted one, which holds nothing.
    for (state, data) in [
        (VersionLifecycleState::Complete, Some(teams)),
        (VersionLifecycleState::Deleted, None),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_history(&viewer).await;
        let at = format!("{VERSIONS}/version/{VERSION}");
        viewer.serve_version(&at, state, &data).await;
        viewer
            .app
            .get(page())
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_not_found();
        assert!(asked(&viewer, &at).await, "the version was read");
    }
}

/// Whether the CDR was asked for `at`.
async fn asked(viewer: &Viewer, at: &str) -> bool {
    let requests = viewer.cdr.received_requests().await;
    requests
        .expect("the requests are recorded")
        .iter()
        .any(|request| request.url.path() == at)
}

#[tokio::test]
async fn the_person_of_the_two_is_the_member_from_either_page() {
    for (at, other) in [(WARD, PHYSICIAN), (PHYSICIAN, WARD)] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_parties(&viewer, &[WARD, PHYSICIAN])
            .await
            .expect("the CDR answers");
        Mock::given(method("POST"))
            .and(path(RELATIONSHIPS))
            .respond_with(ResponseTemplate::new(201))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        added(&viewer, &session, at, other)
            .await
            .assert_redirect_to(format!("/parties/{at}/relationships"));
        let sent = sent(&viewer, "POST").await;
        assert_eq!("PERSON", sent.source.r#type);
        assert_eq!("GROUP", sent.target.r#type);
        let body = serde_json::to_string(&sent).expect("a body");
        assert!(body.contains(r#""code_string":"member_of""#), "{body}");
        assert!(sent.time_validity.is_some_and(|days| days.upper_unbounded));
    }
}

#[tokio::test]
async fn two_parties_that_make_no_membership_are_refused_before_the_cdr_is_asked() {
    for (at, other) in [(PHYSICIAN, PHYSICIAN), (WARD, WARD), (WARD, AGENT)] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_parties(&viewer, &[WARD, PHYSICIAN, AGENT])
            .await
            .expect("the CDR answers");
        Mock::given(method("POST"))
            .and(path(RELATIONSHIPS))
            .respond_with(ResponseTemplate::new(201))
            .expect(0)
            .mount(&viewer.cdr)
            .await;
        added(&viewer, &session, at, other)
            .await
            .assert_invalid_messages(&[("other", "other")]);
    }
}

#[tokio::test]
async fn the_cdr_decides_who_may_add_one() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_parties(&viewer, &[WARD, PHYSICIAN])
        .await
        .expect("the CDR answers");
    Mock::given(method("POST"))
        .and(path(RELATIONSHIPS))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    added(&viewer, &session, WARD, PHYSICIAN)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn a_change_writes_the_new_last_day_and_nothing_else() {
    let (viewer, session) = holding("membership.json").await;
    write(&viewer, 204).await;
    viewer
        .app
        .put(page())
        .header("referer", format!("http://localhost{}", page()))
        .form(sheet("2027-01-31"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(page());
    let mut sent = sent(&viewer, "PUT").await;
    let period = sent.time_validity.take().expect("a period");
    assert_eq!(
        Some("2027-01-31"),
        period.upper.as_ref().map(|day| day.value.as_str())
    );
    let mut held = stored("membership.json");
    held.time_validity = None;
    assert_eq!(held, sent);
}

#[tokio::test]
async fn an_end_closes_the_period_and_keeps_the_rest() {
    let (viewer, session) = holding("membership.json").await;
    write(&viewer, 204).await;
    viewer
        .app
        .post(format!("{}/end", page()))
        .header("referer", format!("http://localhost{}", page()))
        .form([("version", VERSION)])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(page());
    let sent = sent(&viewer, "PUT").await;
    assert_eq!(stored("membership.json").details, sent.details);
    let period = sent.time_validity.expect("a period");
    assert!(!period.upper_unbounded && !period.upper_included);
}

#[tokio::test]
async fn a_newer_version_makes_the_change_stale() {
    let (viewer, session) = holding("membership.json").await;
    write(&viewer, 412).await;
    viewer
        .app
        .put(page())
        .header("referer", format!("http://localhost{}", page()))
        .form(sheet("2027-01-31"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

#[tokio::test]
async fn a_membership_the_identity_provider_keeps_is_not_written() {
    let (viewer, session) = holding("membership-provisioned.json").await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("{}/end", page()))
        .header("referer", format!("http://localhost{}", page()))
        .form([("version", VERSION)])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("owner", "provisioned")]);
}
