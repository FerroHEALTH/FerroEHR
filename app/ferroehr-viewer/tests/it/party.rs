// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party's page over a `wiremock` CDR: the party is read as the latest
//! version of its id, its relationships run both ways with the other ends
//! named, its details carry its versions, and a person's identifier never
//! reaches the page whole.

use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture, imported, serve_party};

/// Where the CDR answers an ad hoc query.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// The invented ward.
const WARD: &str = "1f00aa00-0000-4000-8000-000000000002";

/// The invented physician.
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000003";

/// A result set of the invented parties at `rows`.
fn set_of(rows: &[usize]) -> Result<ResultSet, Box<dyn Error>> {
    let mut set: ResultSet = serde_json::from_str(&fixture("parties.json")?)?;
    let all = std::mem::take(&mut set.rows);
    set.rows = rows
        .iter()
        .filter_map(|row| all.get(*row).cloned())
        .collect();
    Ok(set)
}

/// Answers the query whose text holds `marker` and whose body holds `value`
/// with the parties at `rows`.
async fn answers(
    viewer: &Viewer,
    marker: &str,
    value: &str,
    rows: &[usize],
) -> Result<(), Box<dyn Error>> {
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_string_contains(marker))
        .and(body_string_contains(value))
        .respond_with(ResponseTemplate::new(200).set_body_json(set_of(rows)?))
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

/// Serves the ward, the members that hold a relationship with it and the
/// names of the parties it points to.
async fn serves_ward(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    serve_party(viewer, WARD).await?;
    let mut counted = set_of(&[])?;
    counted.rows = vec![vec![3.into()]];
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains("SELECT COUNT(p/uid/value)"))
        .and(body_string_contains(WARD))
        .respond_with(ResponseTemplate::new(200).set_body_json(counted))
        .mount(&viewer.cdr)
        .await;
    answers(viewer, "ORDER BY p/uid/value", WARD, &[2, 3, 6]).await?;
    answers(viewer, "LIKE $p0", "::*", &[0, 2, 3, 4, 5, 7]).await?;
    stores_apart(viewer, WARD, &fixture("relationships-apart.json")?).await
}

/// Answers the relationships stored on their own of the party `uid` with the
/// JSON array `held`, which no query rooted at `PARTY` answers.
async fn stores_apart(viewer: &Viewer, uid: &str, held: &str) -> Result<(), Box<dyn Error>> {
    let held: Vec<PartyRelationship> = serde_json::from_str(held)?;
    let mut set = set_of(&[])?;
    set.rows = held
        .iter()
        .map(|one| Ok(vec![serde_json::to_value(one)?]))
        .collect::<Result<_, serde_json::Error>>()?;
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains("FROM PARTY_RELATIONSHIP r"))
        .and(body_string_contains(uid))
        .respond_with(ResponseTemplate::new(200).set_body_json(set))
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

#[tokio::test]
async fn a_party_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/parties/{WARD}"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn a_party_shows_its_relationships_both_ways() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_ward(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/relationships"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Party")
        .equals("party.tab", "relationships")
        .equals("party.header.value.name", "Ward 4")
        .equals("party.header.value.kind", "GROUP")
        .equals("party.header.value.identifier.id", "W4")
        .equals("party.header.value.version", 3)
        .has_count("party.relationships.value.rows", 10)
        .equals("party.relationships.value.more", false)
        .equals(
            "party.relationships.value.rows.0.otherName",
            "Acme Hospital",
        )
        .equals("party.relationships.value.rows.0.direction", "outgoing")
        .equals("party.relationships.value.rows.0.from", "2012-01-01")
        .equals(
            "party.relationships.value.rows.4.otherName",
            "Dr Pat Example",
        )
        .equals("party.relationships.value.rows.4.direction", "incoming")
        .equals(
            "party.relationships.value.rows.4.code",
            serde_json::json!(null),
        );
}

/// The text of each query the viewer sent.
async fn asked(viewer: &Viewer) -> Vec<String> {
    let requests = viewer.cdr.received_requests().await.expect("the requests");
    requests
        .iter()
        .filter(|request| request.url.path() == AQL)
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect()
}

/// The CDR logs each party it answers, so a page reads its own rows alone.
#[tokio::test]
async fn a_page_of_relationships_reads_no_party_of_another_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_ward(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/relationships?page=1"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.relationships.value.index", 1);
    let asked = asked(&viewer).await;
    let holds = |text: &str| asked.iter().filter(|query| query.contains(text)).count();
    // Four the ward holds and three others hold come before the ones stored on their own.
    assert_eq!(holds("LIMIT 25 OFFSET 18"), 1, "{asked:?}");
    assert_eq!(holds("ORDER BY p/uid/value"), 0, "{asked:?}");
}

#[tokio::test]
async fn opening_a_party_reads_no_relationship() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_ward(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{WARD}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.header.value.name", "Ward 4");
    let asked = asked(&viewer).await;
    assert!(asked.is_empty(), "the party is no query: {asked:?}");
}

/// A coded membership is no part of the party's own version, so it comes from
/// the query of the relationships stored on their own (#8114).
#[tokio::test]
async fn a_relationship_stored_on_its_own_stands_in_the_list_from_either_end() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_ward(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/relationships"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.relationships.value.rows.7.other", PERSON)
        .equals(
            "party.relationships.value.rows.7.otherName",
            "Dr Pat Example",
        )
        .equals("party.relationships.value.rows.7.code", "member_of")
        .equals("party.relationships.value.rows.7.direction", "incoming")
        .equals("party.relationships.value.rows.7.from", "2026-11-01")
        .equals(
            "party.relationships.value.rows.7.to",
            serde_json::json!(null),
        )
        .equals("party.relationships.value.rows.8.to", "2026-06-30")
        .equals(
            "party.relationships.value.rows.9.otherName",
            "Acme Hospital",
        )
        .equals("party.relationships.value.rows.9.direction", "outgoing");
}

#[tokio::test]
async fn a_refused_read_of_the_relationships_stored_apart_is_no_shorter_list() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains("FROM PARTY_RELATIONSHIP r"))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
    serves_ward(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/relationships"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.header.value.name", "Ward 4")
        .equals("party.relationships.state", "failed")
        .equals("party.relationships.failure.status", 403);
}

#[tokio::test]
async fn a_party_shows_its_details_and_versions() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_party(&viewer, WARD).await.expect("the CDR answers");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/versioned_party/{WARD}/revision_history"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("party-history.json").expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/parties/{WARD}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.tab", "details")
        .equals("party.details.values.0.label", "Type")
        .equals("party.details.values.0.value", "Care unit")
        .equals("party.details.identifiers.0.id", "W4")
        .equals("party.details.contacts.0.value", "Building B, floor 4")
        .equals("party.details.languages.1", "en")
        .has_count("party.details.versions.value", 3)
        .equals("party.details.versions.value.0.number", 3);
}

#[tokio::test]
async fn a_persons_identifier_never_reaches_the_page_whole() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_party(&viewer, PERSON).await.expect("the CDR answers");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/parties/{PERSON}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.header.value.identifier.last", "2210")
        .equals("party.details.identifiers.0.last", "2210")
        .equals("party.details.versions.state", "failed")
        .equals("party.details.versions.failure.status", 403);
    assert!(
        !page.text().contains("SYN-BIG-2210"),
        "a person's identifier reached the page"
    );
}

#[tokio::test]
async fn a_party_the_cdr_does_not_hold_is_its_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/versioned_party/{WARD}/version"
        )))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/parties/{WARD}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.header.state", "failed")
        .equals("party.header.failure.status", 404);
}

#[tokio::test]
async fn a_refused_party_read_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/versioned_party/{WARD}/version"
        )))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/parties/{WARD}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.header.failure.kind", "forbidden")
        .equals("party.header.failure.status", 403);
}

#[tokio::test]
async fn a_login_is_shown_whole_and_a_person_without_a_name_has_none() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let uid = "1f00aa00-0000-4000-8000-000000000021";
    serve_party(&viewer, uid).await.expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{uid}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.header.value.name", Option::<String>::None)
        .equals("party.header.value.type", "Healthcare professional")
        .equals("party.header.value.identifier.id", "ada")
        .equals("party.details.identifiers.0.id", "ada");
}

#[tokio::test]
async fn a_grant_names_its_holder_in_the_header() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let uid = "2a00bb00-0000-4000-8000-000000000033";
    serve_party(&viewer, uid).await.expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{uid}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.header.value.grants.0", "hold_scopes")
        .equals(
            "party.header.value.performer.name",
            "Cleopatra-Wilhelmina van den Bergh-Oosterhuis Example",
        );
}

// RM 1.2.0 common, IMPORTED_VERSION: its content is that of the version it wraps.
#[expect(
    clippy::disallowed_types,
    reason = "the stored fixture is wrapped as the JSON the CDR serves"
)]
#[tokio::test]
async fn a_party_received_from_another_system_opens() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let text = |name| fixture(name).expect("a fixture");
    let set: serde_json::Value = serde_json::from_str(&text("parties.json")).expect("the parties");
    let ward = set["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| &row[0])
        .find(|party| {
            party["uid"]["value"]
                .as_str()
                .is_some_and(|uid| uid.starts_with(WARD))
        })
        .expect("the ward");
    let mut original: serde_json::Value =
        serde_json::from_str(&text("party-version.json")).expect("a version");
    original["data"] = ward.clone();
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/versioned_party/{WARD}/version"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            imported(&original.to_string()).expect("a version"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get(format!("/parties/{WARD}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("party.header.state", "read");
}
