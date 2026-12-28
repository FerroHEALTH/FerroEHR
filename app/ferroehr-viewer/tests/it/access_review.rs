// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access log review over a `wiremock` CDR.
//!
//! A page of the access log across the CDR, AQL over `ACCESS_LOG_ENTRY` that names
//! no EHR, each patient read by EHR id.

use std::collections::BTreeMap;
use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use wiremock::matchers::{body_partial_json, body_string_contains, method, path};
use wiremock::{Mock, MockBuilder, ResponseTemplate};

use crate::support::{AQL, SESSION_COOKIE, Viewer, carried, fixture};

/// The text every query of the review begins with.
const REVIEW: &str = "SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/time_recorded/value >= $from \
     AND l/time_recorded/value <= $to";

/// The body of a query of the review.
#[derive(Serialize)]
struct Asked<'a> {
    q: String,
    offset: u32,
    fetch: u32,
    query_parameters: BTreeMap<&'a str, &'a str>,
}

/// The review's query, before any answer another mount gives to AQL.
fn asked() -> MockBuilder {
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(REVIEW))
}

/// The EHR every entry of the fixture is about.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// A signed-in viewer over the fixture's page of the review.
async fn signed_in() -> Result<(Viewer, String), Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    viewer.serve_fixtures().await?;
    asked()
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("access-log-review.json")?, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    viewer
        .serve_people(&["e/ehr_id/value matches", EHR], fixture("record.json")?)
        .await?;
    Ok((viewer, session))
}

/// Answers the review with `status`.
async fn refuse(status: u16) -> Result<(Viewer, String), Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    viewer.serve_fixtures().await?;
    asked()
        .respond_with(ResponseTemplate::new(status))
        .mount(&viewer.cdr)
        .await;
    Ok((viewer, session))
}

#[tokio::test]
async fn the_review_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get("/access-log")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_review_names_each_patient() {
    let (viewer, session) = signed_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/access-log?from=2026-12-12&to=2026-12-18")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/Review")
        .equals("review.filters.from", "2026-12-12")
        .equals("review.listing.value.more", false)
        .equals("review.listing.value.rows.0.listed.kind", "entry")
        .equals("review.listing.value.rows.0.ehrId", EHR)
        .equals(
            "review.listing.value.rows.0.subject.person.name",
            "Jordan Sample",
        )
        .equals(
            "review.listing.value.rows.0.authorisations.0.code",
            "justification",
        );
    assert!(
        !carried(&page).contains("SYN-000-4821"),
        "the subject identifier never reaches the page"
    );
}

/// The rows of a result set, each the text of one entry.
#[derive(Serialize, Deserialize)]
struct Rows {
    rows: Vec<(Box<RawValue>,)>,
}

/// An answer of `count` entries.
fn entries(count: usize) -> ResponseTemplate {
    let page = fixture("access-log-review.json").expect("a fixture");
    let Rows { mut rows } = serde_json::from_str(&page).expect("a result set");
    let first = rows.swap_remove(0);
    let rows = std::iter::repeat_n(first, count).collect();
    ResponseTemplate::new(200).set_body_json(Rows { rows })
}

#[tokio::test]
async fn the_filters_reach_the_review_as_its_conditions() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    asked()
        .and(body_partial_json(Asked {
            q: format!(
                "{REVIEW} AND l/outcome/result/defining_code/code_string = 'refused' \
                 AND EXISTS l/authorisations[kind/defining_code/code_string = 'emergency']/reason \
                 ORDER BY l/time_recorded/value DESC"
            ),
            offset: 100,
            fetch: 51,
            query_parameters: BTreeMap::from([
                ("from", "2026-12-12T00:00:00Z"),
                ("to", "2026-12-18T23:59:59.999Z"),
            ]),
        }))
        .respond_with(entries(0))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/access-log?from=2026-12-12&to=2026-12-18&refused=true&ground=emergency&page=2&size=50")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("review.listing.state", "read")
        .equals("review.listing.value.more", false);
}

/// One entry past the page says that there is a next one, and is not drawn.
#[tokio::test]
async fn a_review_without_filters_asks_for_every_entry_and_knows_the_next_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_fixtures().await.expect("the fixtures mount");
    asked()
        .and(body_string_contains(format!(
            "{REVIEW} ORDER BY l/time_recorded/value DESC"
        )))
        .respond_with(entries(26))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("review.listing.value.rows", 25)
        .equals("review.listing.value.more", true);
}

#[tokio::test]
async fn a_review_the_cdr_refuses_is_the_no_access_page() {
    let (viewer, session) = refuse(403).await.expect("the user signs in");
    let page = viewer
        .app
        .get("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia().component("Error");
}

#[tokio::test]
async fn a_cdr_without_its_audit_store_is_drawn_as_its_failure() {
    let (viewer, session) = refuse(409).await.expect("the user signs in");
    let page = viewer
        .app
        .get("/access-log")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("review.listing.state", "failed")
        .equals("review.listing.failure.status", 409);
}
