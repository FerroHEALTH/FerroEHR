// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list over a `wiremock` CDR: a page and its count are AQL over the
//! demographic store with the user's own credential, a search travels in the
//! body and never in a request line, and a reveal reads the person.

use std::collections::BTreeMap;
use std::error::Error;

use app::cdr::parties::{Narrowing, PartyKind};
use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::query::ResultSet;
use serde::Serialize;
use wiremock::matchers::{body_partial_json, body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// Where the CDR answers an ad hoc query.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// A person of the invented page.
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000003";

/// The part of an ad hoc query's body a mock matches.
#[derive(Serialize)]
struct Asked<'a> {
    q: &'a str,
    query_parameters: &'a BTreeMap<String, String>,
}

/// Answers `aql` with `parameters` alone with `body`, once.
async fn answer(viewer: &Viewer, aql: &str, parameters: &BTreeMap<String, String>, body: String) {
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_partial_json(Asked {
            q: aql,
            query_parameters: parameters,
        }))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

/// The result set of the invented parties `name` holds by their ids, one
/// whole party per row in the order of the ids.
fn held_by_id(name: &str) -> Result<String, Box<dyn Error>> {
    let held: BTreeMap<String, Box<serde_json::value::RawValue>> =
        serde_json::from_str(&fixture(name)?)?;
    let rows: Vec<[&serde_json::value::RawValue; 1]> =
        held.values().map(|party| [party.as_ref()]).collect();
    Ok(format!(
        r#"{{ "columns": [], "rows": {} }}"#,
        serde_json::to_string(&rows)?
    ))
}

/// Answers the page of `narrowing` at `offset` of `limit` with `page`, its
/// count with 1206 and the parties named beside it with `beside`.
async fn serves(
    viewer: &Viewer,
    narrowing: &Narrowing,
    (offset, limit): (u64, u16),
    page: String,
    beside: String,
) {
    let (aql, parameters) = narrowing.page(offset, limit);
    answer(viewer, &aql, &parameters, page).await;
    let (count, parameters) = narrowing.count();
    let counted = String::from(r#"{ "columns": [], "rows": [[1206]] }"#);
    answer(viewer, &count, &parameters, counted).await;
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains("p/uid/value LIKE $p0"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(beside, "application/json"))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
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
    let page = fixture("parties.json").expect("a fixture");
    let beside = held_by_id("roles.json").expect("the roles");
    serves(&viewer, &Narrowing::default(), (50, 50), page, beside).await;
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
        .has_count("parties.listing.value.rows", 11)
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
    let narrowing = Narrowing {
        term: Some(String::from("pat")),
        kind: Some(PartyKind::Person),
    };
    let page = fixture("parties.json").expect("a fixture");
    let beside = held_by_id("roles.json").expect("the roles");
    serves(&viewer, &narrowing, (0, 25), page, beside).await;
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
        .and(path(AQL))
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
    let logins = || held_by_id("login-parties.json").expect("the logins");
    serves(&viewer, &Narrowing::default(), (0, 25), logins(), logins()).await;
    let page = viewer
        .app
        .get("/parties")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("parties.listing.value.rows.6.grants.0", "hold_scopes")
        .equals(
            "parties.listing.value.rows.6.performer.identifier.id",
            "ada",
        )
        .equals("parties.listing.value.rows.0.name", Option::<String>::None)
        .equals(
            "parties.listing.value.rows.0.type",
            "Healthcare professional",
        )
        .equals("parties.listing.value.rows.0.identifier.id", "ada")
        .equals(
            "parties.listing.value.rows.0.performer",
            Option::<String>::None,
        );
}

#[tokio::test]
async fn a_role_names_its_performer_when_the_user_may_read_that_party() {
    for readable in [true, false] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        let narrowing = Narrowing {
            term: None,
            kind: Some(PartyKind::Role),
        };
        let beside = if readable {
            fixture("parties.json").expect("a fixture")
        } else {
            String::from(r#"{ "columns": [], "rows": [] }"#)
        };
        let page = held_by_id("roles.json").expect("the roles");
        serves(&viewer, &narrowing, (0, 25), page, beside).await;
        let page = viewer
            .app
            .post("/parties")
            .form(BTreeMap::from([("kind", "ROLE")]))
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        let page = page.assert_inertia();
        let page = page.equals("parties.listing.value.rows.2.name", "Physician");
        if readable {
            page.equals("parties.listing.value.rows.2.performer.uid", PERSON)
                .equals(
                    "parties.listing.value.rows.2.performer.name",
                    "Dr Pat Example",
                );
        } else {
            page.equals(
                "parties.listing.value.rows.2.performer",
                Option::<String>::None,
            );
        }
    }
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

/// The relationships the CDR stores on their own count beside those a party
/// holds, each once at either end, and a refused count is no zero (#8120).
#[tokio::test]
async fn the_list_counts_the_relationships_stored_on_their_own() {
    const WARD: &str = "1f00aa00-0000-4000-8000-000000000002";
    let rows = |end: &str, party: &str| {
        format!(
            r#"{{"rows":[["6f00ff00-0000-4000-8000-00000000000{end}::example.cdr::1","{party}"],
            ["6f00ff00-0000-4000-8000-000000000009::example.cdr::1","{party}"]]}}"#
        )
    };
    for refused in [false, true] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        let page = fixture("parties.json").expect("a fixture");
        let beside = held_by_id("roles.json").expect("the roles");
        serves(&viewer, &Narrowing::default(), (0, 25), page, beside).await;
        for (end, number) in [("source", "1"), ("target", "2")] {
            let answer = if refused {
                ResponseTemplate::new(403)
            } else {
                ResponseTemplate::new(200).set_body_raw(rows(number, WARD), "application/json")
            };
            Mock::given(method("POST"))
                .and(path(AQL))
                .and(body_string_contains(format!(
                    "SELECT DISTINCT r/uid/value, r/{end}/id/value"
                )))
                .and(body_string_contains(WARD))
                .respond_with(answer)
                .mount(&viewer.cdr)
                .await;
        }
        let page = viewer
            .app
            .get("/parties")
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        let page = page.assert_inertia();
        page.equals("parties.listing.state", "read")
            .equals("parties.listing.value.rows.1.relationships", 4);
        if refused {
            page.equals("parties.listing.value.apart.state", "failed")
                .equals("parties.listing.value.apart.failure.status", 403);
        } else {
            page.equals("parties.listing.value.apart.state", "read")
                .equals(&format!("parties.listing.value.apart.value.{WARD}"), 3);
        }
    }
}
