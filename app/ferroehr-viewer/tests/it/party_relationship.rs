// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Adding a relationship over a `wiremock` CDR: the picker's search, and the
//! `PUT` with `If-Match` of the relationship's source party that keeps what
//! the party holds (ITS-REST 1.1.0 Demographic API, RM
//! `PARTY.relationships`).

use std::collections::BTreeMap;
use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::query::ResultSet;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// Where the CDR answers an ad hoc query.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// The Demographic API at the CDR.
const DEMOGRAPHIC: &str = "/ferroehr/rest/openehr/v1/demographic";

/// The invented ward, a group at version 3.
const WARD: &str = "1f00aa00-0000-4000-8000-000000000002";

/// The invented physician, a person at version 2.
const PHYSICIAN: &str = "1f00aa00-0000-4000-8000-000000000003";

/// The invented parties at `rows`.
fn set_of(rows: &[usize]) -> Result<ResultSet, Box<dyn Error>> {
    let mut set: ResultSet = serde_json::from_str(&fixture("parties.json")?)?;
    let all = std::mem::take(&mut set.rows);
    set.rows = rows
        .iter()
        .filter_map(|row| all.get(*row).cloned())
        .collect();
    Ok(set)
}

/// Serves the ward and the physician by their ids.
async fn serve_parties(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    for (uid, row) in [(WARD, 1), (PHYSICIAN, 2)] {
        Mock::given(method("POST"))
            .and(path(AQL))
            .and(body_string_contains(format!("{uid}::*")))
            .respond_with(ResponseTemplate::new(200).set_body_json(set_of(&[row])?))
            .mount(&viewer.cdr)
            .await;
    }
    Ok(())
}

/// The dialog's form for the ward and the physician.
fn form(direction: &str) -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("other", PHYSICIAN.to_owned()),
        ("name", "Supervises".to_owned()),
        ("direction", direction.to_owned()),
        ("from", "2026-12-18".to_owned()),
        ("to", String::new()),
    ])
}

/// Posts `form` on the ward's page while the CDR serves both parties.
async fn posted(
    viewer: &Viewer,
    form: BTreeMap<&'static str, String>,
) -> laravel::testing::TestResponse {
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_parties(viewer).await.expect("the CDR answers");
    viewer
        .app
        .post(format!("/parties/{WARD}/relationships"))
        .header("referer", format!("http://localhost/parties/{WARD}"))
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
}

/// Asserts that the relationship in `direction` commits the party `uid` of
/// `kind` over its version `version`, `target` as its target, and `kept` of
/// what the party held.
async fn commits(
    direction: &str,
    (kind, uid, version): (&str, &str, u32),
    target: &str,
    kept: &str,
) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    Mock::given(method("PUT"))
        .and(path(format!("{DEMOGRAPHIC}/{kind}/{uid}")))
        .and(header(
            "if-match",
            format!("\"{uid}::example.cdr::{version}\"").as_str(),
        ))
        .and(body_string_contains("Supervises"))
        .and(body_string_contains("2026-12-18"))
        .and(body_string_contains(target))
        .and(body_string_contains(kept))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                set_of(&[1])
                    .expect("a party")
                    .rows
                    .first()
                    .and_then(|row| row.first()),
            ),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    posted(&viewer, form(direction))
        .await
        .assert_redirect_to(format!("/parties/{WARD}"));
}

/// Asserts that `form` is refused with `expected` and nothing is written.
async fn refused(form: BTreeMap<&'static str, String>, expected: (&str, &str)) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&viewer.cdr)
        .await;
    posted(&viewer, form)
        .await
        .assert_invalid_messages(&[expected]);
}

#[tokio::test]
async fn an_outgoing_relationship_is_the_next_version_of_the_page_s_party() {
    commits("outgoing", ("group", WARD, 3), PHYSICIAN, "Orders from").await;
}

#[tokio::test]
async fn an_incoming_relationship_is_the_next_version_of_the_other_party() {
    commits("incoming", ("person", PHYSICIAN, 2), WARD, "Employed by").await;
}

#[tokio::test]
async fn a_version_conflict_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(412))
        .mount(&viewer.cdr)
        .await;
    posted(&viewer, form("outgoing"))
        .await
        .assert_invalid_messages(&[("cdr", "refused:412")]);
}

#[tokio::test]
async fn a_party_the_cdr_does_not_hold_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(ResponseTemplate::new(200).set_body_json(set_of(&[]).expect("a set")))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/parties/{WARD}/relationships"))
        .header("referer", format!("http://localhost/parties/{WARD}"))
        .form(form("outgoing"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "refused:404")]);
}

#[tokio::test]
async fn a_relationship_without_a_party_is_refused_on_the_form() {
    let mut form = form("outgoing");
    form.remove("other");
    refused(form, ("other", "other")).await;
}

#[tokio::test]
async fn an_id_that_is_no_party_id_is_refused_on_the_form() {
    let mut form = form("outgoing");
    form.insert("other", "ward".to_owned());
    refused(form, ("other", "other")).await;
}

#[tokio::test]
async fn a_relationship_without_a_name_is_refused_on_the_form() {
    let mut form = form("outgoing");
    form.remove("name");
    refused(form, ("name", "name")).await;
}

#[tokio::test]
async fn a_name_over_200_characters_is_refused_on_the_form() {
    let mut form = form("outgoing");
    form.insert("name", "a".repeat(201));
    refused(form, ("name", "nameLength")).await;
}

#[tokio::test]
async fn a_direction_of_neither_way_is_refused_on_the_form() {
    refused(form("both"), ("direction", "direction")).await;
}

#[tokio::test]
async fn a_last_day_before_the_first_is_refused_on_the_form() {
    let mut form = form("outgoing");
    form.insert("to", "2026-12-17".to_owned());
    refused(form, ("to", "period")).await;
}

#[tokio::test]
async fn the_picker_answers_names_and_kinds_and_no_identifier() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains("*Pat*"))
        .and(body_string_contains("LIMIT 8"))
        .respond_with(ResponseTemplate::new(200).set_body_json(set_of(&[2]).expect("a set")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post("/parties/choices")
        .form([("q", "Pat")])
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("state", "read");
    answer.assert_json_path("value.0.uid", PHYSICIAN);
    answer.assert_json_path("value.0.name", "Dr Pat Example");
    answer.assert_json_path("value.0.kind", "PERSON");
    answer.assert_dont_see("SYN-BIG");
}
