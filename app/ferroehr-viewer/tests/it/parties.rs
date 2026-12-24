// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list over a `wiremock` CDR: a page is the CDR's party list read
//! with the user's own credential, a search travels in its body and never in a
//! request line, and a reveal reads the person.

use std::collections::BTreeMap;
use std::error::Error;

use app::cdr::parties::PartyKind;
use app::cdr::party_list::PartyQuery;
use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::query::ResultSet;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// Where the CDR answers its party list.
const LIST: &str = "/ferroehr/rest/extensions/v1/demographic/party-list";

/// A person of the invented page.
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000003";

/// Answers the invented page for `query` alone.
async fn serves(viewer: &Viewer, query: &PartyQuery) -> Result<(), Box<dyn Error>> {
    Mock::given(method("POST"))
        .and(path(LIST))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(query))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("party-list.json")?, "application/json"),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

#[tokio::test]
async fn the_party_list_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/parties")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_list_reads_a_page_of_the_demographic_store() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let query = PartyQuery {
        offset: 50,
        limit: 50,
        ..PartyQuery::default()
    };
    serves(&viewer, &query).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/parties?page=1&size=50")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Parties")
        .equals("parties.listing.state", "read")
        .equals("parties.listing.value.total", 1206)
        .equals("parties.listing.value.index", 1)
        .has_count("parties.listing.value.rows", 20)
        .equals("parties.listing.value.rows.0.name", "Acme Hospital")
        .equals("parties.listing.value.rows.0.kind", "ORGANISATION")
        .equals("parties.listing.value.rows.0.identifier.id", "AGB-0001")
        .equals(
            "parties.listing.value.rows.0.roles.0.name",
            "Healthcare provider",
        )
        .equals("parties.listing.value.rows.0.relationships", 1)
        .equals("parties.listing.value.rows.2.name", "Dr Pat Example")
        .equals("parties.listing.value.rows.2.identifier.last", "2210")
        .equals(
            "parties.listing.value.rows.2.identifier.id",
            Option::<String>::None,
        );
}

#[tokio::test]
async fn a_search_and_a_kind_travel_in_the_body() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let query = PartyQuery {
        search: Some(String::from("pat")),
        uid: None,
        kind: Some(PartyKind::Person),
        offset: 0,
        limit: 25,
    };
    serves(&viewer, &query).await.expect("the CDR answers");
    let page = viewer
        .app
        .post("/parties")
        .form(BTreeMap::from([("q", " pat "), ("kind", "PERSON")]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("parties.search", "pat")
        .equals("parties.kind", "PERSON")
        .equals("parties.listing.state", "read");
    for request in viewer.cdr.received_requests().await.unwrap_or_default() {
        assert!(
            !request.url.as_str().contains("pat"),
            "a search term reached a request line"
        );
    }
}

#[tokio::test]
async fn a_refused_page_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(LIST))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/parties")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("parties.listing.state", "failed")
        .equals("parties.listing.failure.kind", "forbidden")
        .equals("parties.listing.failure.status", 403);
}

#[tokio::test]
async fn a_grant_names_its_holder_and_a_nameless_person_shows_its_login() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let query = PartyQuery {
        limit: 25,
        ..PartyQuery::default()
    };
    serves(&viewer, &query).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/parties")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("parties.listing.value.rows.11.grants.0", "hold_scopes")
        .equals(
            "parties.listing.value.rows.11.performer.identifier.id",
            "ada",
        )
        .equals("parties.listing.value.rows.13.name", Option::<String>::None)
        .equals(
            "parties.listing.value.rows.13.type",
            "Healthcare professional",
        )
        .equals("parties.listing.value.rows.13.identifier.id", "ada")
        .equals(
            "parties.listing.value.rows.0.performer",
            Option::<String>::None,
        );
}

#[tokio::test]
async fn a_reveal_reads_the_persons_identifier() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let set: ResultSet =
        serde_json::from_str(&fixture("parties.json").expect("a fixture")).expect("a result set");
    let person = set
        .rows
        .get(2)
        .and_then(|row| row.first())
        .expect("a person");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/person/{PERSON}"
        )))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(person))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post(format!("/parties/{PERSON}/identifier"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("identifier", "SYN-BIG-2210");
}

#[tokio::test]
async fn a_refused_reveal_answers_no_identifier_and_the_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/person/{PERSON}"
        )))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post(format!("/parties/{PERSON}/identifier"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("identifier", Option::<String>::None);
    answer.assert_json_path("failure.status", 404);
}
