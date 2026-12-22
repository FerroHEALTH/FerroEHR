// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Giving a role of the access policy to a party, and the search for the
//! party it goes to.

use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_string_contains, header, headers, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::access::{ROLE, serves_role};
use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// The Demographic API's creation of a role.
const CREATE: &str = "/ferroehr/rest/openehr/v1/demographic/role";

/// The person the role goes to.
const TO: &str = "1f00aa00-0000-4000-8000-000000000003";

/// The form the dialog posts, with `until` as its last day.
fn gift(until: &str, reason: &str) -> [(&'static str, String); 6] {
    [
        ("role", String::from(ROLE)),
        ("to", String::from(TO)),
        ("kind", String::from("PERSON")),
        ("from", String::from("2027-01-01")),
        ("until", until.to_owned()),
        ("reason", reason.to_owned()),
    ]
}

#[tokio::test]
async fn a_gift_creates_the_role_for_the_party_with_its_days_and_reason() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_role(&viewer).await.expect("the role's reads");
    Mock::given(method("POST"))
        .and(path(CREATE))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        // NOTE: wiremock splits a header value at its commas, so the two pairs are matched apart.
        .and(headers(
            "openehr-audit-details",
            vec![
                "change_type.code_string=\"249\"",
                "description.value=\"Joins Ward 4\"",
            ],
        ))
        .and(body_string_contains(format!(r#""performer":{{"_type":"PARTY_REF","namespace":"demographic","type":"PERSON","id":{{"_type":"HIER_OBJECT_ID","value":"{TO}"}}}}"#)))
        .and(body_string_contains(r#""lower":{"_type":"DV_DATE","value":"2027-01-01"}"#))
        .and(body_string_contains(r#""upper":{"_type":"DV_DATE","value":"2027-06-30"}"#))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/access-policy/grants")
        .header("referer", "http://localhost/access-policy/grants")
        .form(gift("2027-06-30", "Joins Ward 4"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/access-policy/grants");
    let created = viewer
        .cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|request| request.method == http::Method::POST && request.url.path() == CREATE)
        .expect("the role is created");
    let body = String::from_utf8(created.body).expect("a JSON body");
    assert!(
        !body.contains(r#""uid""#),
        "the new role carries no version id of the source"
    );
    assert!(
        body.contains(r#""capabilities""#),
        "the new role holds the source's grants"
    );
}

#[tokio::test]
async fn a_last_day_before_the_first_is_refused_before_the_cdr() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/access-policy/grants")
        .header("referer", "http://localhost/access-policy/grants")
        .form(gift("2026-12-31", "Joins Ward 4"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid(&["until"]);
}

#[tokio::test]
async fn a_role_cannot_perform_a_role() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let mut form = gift("", "Joins Ward 4");
    form[2].1 = String::from("ROLE");
    viewer
        .app
        .post("/access-policy/grants")
        .header("referer", "http://localhost/access-policy/grants")
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid(&["kind"]);
}

#[tokio::test]
async fn a_reason_no_header_carries_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .post("/access-policy/grants")
        .header("referer", "http://localhost/access-policy/grants")
        .form(gift("", "Joins \"Ward 4\""))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid(&["reason"]);
}

#[tokio::test]
async fn a_gift_the_cdr_refuses_comes_back_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_role(&viewer).await.expect("the role's reads");
    Mock::given(method("POST"))
        .and(path(CREATE))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/access-policy/grants")
        .header("referer", "http://localhost/access-policy/grants")
        .form(gift("", "Joins Ward 4"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "forbidden:403")]);
}

#[tokio::test]
async fn the_search_offers_actors_and_never_a_role() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("parties.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/access-policy/actors")
        .header("referer", "http://localhost/access-policy/grants")
        .header("accept", "application/json")
        .form([("q", "person")])
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    let found: Found = serde_json::from_str(&answer.text()).expect("the actors");
    assert_eq!(
        found.actors.len(),
        10,
        "every actor the CDR found is offered"
    );
    assert!(
        found.actors.iter().all(|actor| actor.kind != "ROLE"),
        "no role is offered"
    );
}

#[tokio::test]
async fn a_search_the_cdr_refuses_answers_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/access-policy/actors")
        .header("referer", "http://localhost/access-policy/grants")
        .header("accept", "application/json")
        .form([("q", "person")])
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("failure.status", 403);
}

/// The search's answer, as far as the cases read it.
#[derive(serde::Deserialize)]
struct Found {
    /// The parties offered.
    actors: Vec<Offered>,
}

/// One party offered.
#[derive(serde::Deserialize)]
struct Offered {
    /// Its kind.
    kind: String,
}
