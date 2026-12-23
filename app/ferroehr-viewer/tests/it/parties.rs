// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list over a `wiremock` CDR: a page and its count are the CDR's
//! demographic AQL with the user's own credential, each role a page names is
//! read from the Demographic API, a search term travels as a query
//! parameter and never in a request line, and a reveal reads the person.

use std::collections::BTreeMap;
use std::error::Error;

use app::cdr::parties::{Narrowing, PartyKind};
use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::demographic::party::Party;
use wiremock::matchers::{body_partial_json, body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// Where the CDR answers an ad hoc query.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// A person of the invented page.
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000003";

/// The part of an ad hoc query's body a mock matches: its AQL and parameters.
#[derive(serde::Serialize)]
struct Asked<'a> {
    q: &'a str,
    query_parameters: &'a BTreeMap<String, String>,
}

/// Answers the page and the count of `narrowing` at `offset` of `limit`.
async fn serves(
    viewer: &Viewer,
    narrowing: &Narrowing,
    offset: u64,
    limit: u16,
) -> Result<(), Box<dyn Error>> {
    let (page, page_parameters) = narrowing.page(offset, limit);
    let (count, count_parameters) = narrowing.count();
    for (aql, parameters, answer) in [
        (page, page_parameters, "parties.json"),
        (count, count_parameters, "count-parties.json"),
    ] {
        Mock::given(method("POST"))
            .and(path(AQL))
            .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
            .and(body_partial_json(Asked {
                q: &aql,
                query_parameters: &parameters,
            }))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(fixture(answer)?, "application/json"),
            )
            .expect(1)
            .mount(&viewer.cdr)
            .await;
    }
    Ok(())
}

/// Answers every role of the invented page.
async fn serves_roles(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    let roles: BTreeMap<String, Party> = serde_json::from_str(&fixture("roles.json")?)?;
    for (id, role) in roles {
        Mock::given(method("GET"))
            .and(path(format!(
                "/ferroehr/rest/openehr/v1/demographic/role/{id}"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(role))
            .mount(&viewer.cdr)
            .await;
    }
    Ok(())
}

/// An id of the invented relationships.
#[derive(serde::Deserialize)]
struct Id {
    /// Its text.
    value: String,
}

/// The source of an invented relationship.
#[derive(serde::Deserialize)]
struct Source {
    /// The party's id.
    id: Id,
}

/// An invented relationship stored on its own, as much of it as is counted.
#[derive(serde::Deserialize)]
struct Stored {
    /// Its id.
    uid: Id,
    /// Its source.
    source: Source,
}

/// Answers the count of the relationships stored on their own with `status`,
/// each invented one beside its source, as a `DISTINCT` query answers them.
async fn serves_counts(viewer: &Viewer, status: u16) -> Result<(), Box<dyn Error>> {
    let held: Vec<Stored> = serde_json::from_str(&fixture("relationships-apart.json")?)?;
    let mut set: ResultSet = serde_json::from_str(&fixture("count-parties.json")?)?;
    set.rows = held
        .into_iter()
        .map(|one| vec![one.uid.value.into(), one.source.id.value.into()])
        .collect();
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains("SELECT DISTINCT r/uid/value"))
        .respond_with(ResponseTemplate::new(status).set_body_json(set))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

/// A count that fails is no zero: the column stays empty and the page says
/// why (#8120).
#[tokio::test]
async fn a_refused_count_of_relationships_is_no_zero() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves(&viewer, &Narrowing::default(), 0, 25)
        .await
        .expect("the CDR answers");
    serves_roles(&viewer).await.expect("the roles are served");
    serves_counts(&viewer, 403)
        .await
        .expect("the count is refused");
    let page = viewer
        .app
        .get("/parties")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("parties.listing.value.rows.0.name", "Acme Hospital")
        .equals(
            "parties.listing.value.rows.0.relationships",
            Option::<usize>::None,
        )
        .equals("parties.listing.value.relationships.status", 403);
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
    serves(&viewer, &Narrowing::default(), 50, 50)
        .await
        .expect("the CDR answers");
    serves_roles(&viewer).await.expect("the roles are served");
    serves_counts(&viewer, 200)
        .await
        .expect("the relationships are counted");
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
        .equals("parties.listing.value.rows.0.identifier", "AGB-0001")
        .equals(
            "parties.listing.value.rows.0.roles.0",
            "Healthcare provider",
        )
        .equals("parties.listing.value.rows.0.relationships", 1)
        // Four held in the ward and one stored on its own; three and one of the physician.
        .equals("parties.listing.value.rows.1.relationships", 5)
        .equals("parties.listing.value.rows.2.relationships", 4)
        .equals(
            "parties.listing.value.relationships",
            Option::<String>::None,
        )
        .equals("parties.listing.value.rows.2.name", "Dr Pat Example")
        .equals("parties.listing.value.rows.2.identifierLast", "2210")
        .equals(
            "parties.listing.value.rows.2.identifier",
            Option::<String>::None,
        )
        .equals("parties.listing.value.roles", Option::<String>::None);
}

#[tokio::test]
async fn a_search_and_a_kind_travel_as_parameters_and_a_root() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let narrowing = Narrowing {
        term: Some(String::from("pat")),
        kind: Some(PartyKind::Person),
    };
    serves(&viewer, &narrowing, 0, 25)
        .await
        .expect("the CDR answers");
    serves_roles(&viewer).await.expect("the roles are served");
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
async fn a_refused_role_read_keeps_the_page_and_says_so() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves(&viewer, &Narrowing::default(), 0, 25)
        .await
        .expect("the CDR answers");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/parties")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("parties.listing.state", "read")
        .has_count("parties.listing.value.rows.0.roles", 0)
        .equals("parties.listing.value.roles.status", 500);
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
