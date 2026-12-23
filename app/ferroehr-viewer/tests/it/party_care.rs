// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party's Care tab over a `wiremock` CDR.
//!
//! It holds the relationships that reach the party, their patients masked, the members of a team counted by their
//! live memberships, and a refusal drawn with its status.

use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use serde::Deserialize;
use wiremock::matchers::{body_string_contains, header, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// Where the CDR answers an ad hoc query.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// Where the CDR lists the relationships that reach a carer.
const CARE: &str = "/ferroehr/rest/extensions/v1/care_relationship";

/// The invented ward.
const WARD: &str = "1f00aa00-0000-4000-8000-000000000002";

/// The invented physician, a member of the ward.
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000003";

/// The invented relationships, the ward's memberships and the patients.
#[derive(Deserialize)]
struct Invented {
    /// Four that name the ward, and one that names the physician.
    relationships: Vec<PartyRelationship>,
    /// Nine live ones of persons, an ended one and an organisation's.
    memberships: Vec<PartyRelationship>,
    /// The patients of the relationships.
    patients: Vec<Party>,
}

/// The invented fixture.
fn invented() -> Result<Invented, Box<dyn Error>> {
    Ok(serde_json::from_str(&fixture("party-care.json")?)?)
}

/// A result set of `cells`, one a row.
fn set_of<T: serde::Serialize>(cells: &[T]) -> Result<ResultSet, Box<dyn Error>> {
    let mut set: ResultSet = serde_json::from_str(&fixture("parties.json")?)?;
    set.rows = cells
        .iter()
        .map(|cell| Ok(vec![serde_json::to_value(cell)?]))
        .collect::<Result<_, serde_json::Error>>()?;
    Ok(set)
}

/// The invented parties at `rows` of the party list.
fn listed(rows: &[usize]) -> Result<Vec<Party>, Box<dyn Error>> {
    let set: ResultSet = serde_json::from_str(&fixture("parties.json")?)?;
    rows.iter()
        .filter_map(|row| set.rows.get(*row).and_then(|row| row.first()))
        .map(|cell| Ok(Party::deserialize(cell)?))
        .collect()
}

/// Answers the query whose body holds each of `markers` with `set`.
async fn answers(viewer: &Viewer, markers: [&str; 2], set: ResultSet) {
    let [first, second] = markers;
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_string_contains(first))
        .and(body_string_contains(second))
        .respond_with(ResponseTemplate::new(200).set_body_json(set))
        .mount(&viewer.cdr)
        .await;
}

/// Serves the party `uid` at `row` of the party list, `relationships` as
/// the page `offset` that reaches it, the patients, the ward and its
/// memberships.
async fn serves(
    viewer: &Viewer,
    uid: &str,
    row: usize,
    offset: &str,
    relationships: &[PartyRelationship],
) -> Result<(), Box<dyn Error>> {
    let held = invented()?;
    answers(viewer, ["LIKE $uid", uid], set_of(&listed(&[row])?)?).await;
    Mock::given(method("GET"))
        .and(path(CARE))
        .and(query_param("carer", uid))
        .and(query_param("offset", offset))
        .and(query_param("fetch", "25"))
        .respond_with(ResponseTemplate::new(200).set_body_json(relationships))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let mut parties = held.patients;
    parties.extend(listed(&[1])?);
    answers(viewer, ["LIKE $p0", "::*"], set_of(&parties)?).await;
    answers(viewer, ["'member_of'", WARD], set_of(&held.memberships)?).await;
    Ok(())
}

#[tokio::test]
async fn a_team_lists_its_patients_with_its_live_members() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let held = invented().expect("the fixture");
    let ward = held.relationships.get(..4).expect("the ward's");
    serves(&viewer, WARD, 1, "0", ward)
        .await
        .expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/care"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Party")
        .equals("party.tab", "care")
        .equals("party.header.value.name", "Ward 4")
        .has_count("party.care.value.rows", 4)
        .equals("party.care.value.more", false)
        .equals("party.care.value.rows.0.name", "Jordan Sample")
        .equals("party.care.value.rows.0.identifierLast", "4821")
        .equals("party.care.value.rows.0.role.code", "PPRF")
        .equals("party.care.value.rows.0.from", "2026-12-16")
        .equals("party.care.value.rows.0.team.uid", WARD)
        .equals("party.care.value.rows.0.team.members", 9);
    assert!(
        !page.text().contains("SYN-4821"),
        "a patient's identifier reached the page"
    );
}

#[tokio::test]
async fn a_person_holds_care_itself_or_through_a_team() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let held = invented().expect("the fixture");
    serves(&viewer, PERSON, 2, "0", &held.relationships)
        .await
        .expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{PERSON}/care"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("party.care.value.rows", 5)
        .equals("party.care.value.rows.0.team.name", "Ward 4")
        .equals("party.care.value.rows.0.team.members", 9)
        .equals("party.care.value.rows.4.name", "Robin Example")
        .equals("party.care.value.rows.4.role.code", "ATND")
        .equals("party.care.value.rows.4.team", serde_json::json!(null));
}

#[tokio::test]
async fn a_full_page_offers_the_next_one() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let held = invented().expect("the fixture");
    let full: Vec<PartyRelationship> = held.relationships.into_iter().cycle().take(25).collect();
    serves(&viewer, WARD, 1, "25", &full)
        .await
        .expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/care?page=1"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.care.value.index", 1)
        .equals("party.care.value.more", true);
}

#[tokio::test]
async fn a_patient_the_cdr_does_not_answer_keeps_its_row_without_a_name() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let held = invented().expect("the fixture");
    let ward = listed(&[1]).expect("the ward");
    answers(&viewer, ["LIKE $uid", WARD], set_of(&ward).expect("a set")).await;
    Mock::given(method("GET"))
        .and(path(CARE))
        .respond_with(ResponseTemplate::new(200).set_body_json(held.relationships.get(..1)))
        .mount(&viewer.cdr)
        .await;
    answers(&viewer, ["LIKE $p0", "::*"], set_of(&ward).expect("a set")).await;
    let none: [Party; 0] = [];
    answers(
        &viewer,
        ["'member_of'", WARD],
        set_of(&none).expect("a set"),
    )
    .await;
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/care"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("party.care.value.rows", 1)
        .equals("party.care.value.rows.0.name", serde_json::json!(null))
        .equals("party.care.value.rows.0.team.members", 0);
}

#[tokio::test]
async fn a_refused_list_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let ward = listed(&[1]).expect("the ward");
    answers(&viewer, ["LIKE $uid", WARD], set_of(&ward).expect("a set")).await;
    Mock::given(method("GET"))
        .and(path(CARE))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/care"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.header.value.name", "Ward 4")
        .equals("party.care.state", "failed")
        .equals("party.care.failure.status", 403);
}
