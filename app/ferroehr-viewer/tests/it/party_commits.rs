// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party's Contributions tab over a `wiremock` CDR.
//!
//! One query names the party and its members of today, the days asked for and one page, and a
//! refusal is drawn with its status.

use std::collections::BTreeMap;
use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::query::ResultSet;
use serde::Deserialize;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// Where the CDR answers an ad hoc query.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// The invented ward.
const WARD: &str = "1f00aa00-0000-4000-8000-000000000002";

/// The invented physician, a member of the ward.
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000003";

/// What marks the query of the changes.
const CHANGES: &str = "v[ALL_VERSIONS] CONTAINS COMPOSITION c";

/// An ad hoc query as the viewer sends it.
#[derive(Debug, Deserialize)]
struct Asked {
    /// Its text.
    q: String,
    /// Its parameters.
    query_parameters: BTreeMap<String, String>,
}

/// An invented change and who committed it.
#[derive(Deserialize)]
struct Committed {
    /// The cells the query selects.
    row: Vec<Option<String>>,
}

/// The invented memberships.
#[derive(Deserialize)]
struct Invented {
    /// Nine live ones of persons, an ended one and an organisation's.
    memberships: Vec<openehr_rm::v1_2::demographic::party_relationship::PartyRelationship>,
}

/// A result set of no row.
fn empty() -> Result<ResultSet, Box<dyn Error>> {
    let mut set: ResultSet = serde_json::from_str(&fixture("parties.json")?)?;
    set.rows.clear();
    Ok(set)
}

/// Answers each query whose body holds `marker` with `answer`.
async fn answers(viewer: &Viewer, marker: &str, answer: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(marker))
        .respond_with(answer)
        .mount(&viewer.cdr)
        .await;
}

/// Serves the ward and its memberships.
async fn serves_ward(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    let all: ResultSet = serde_json::from_str(&fixture("parties.json")?)?;
    let mut ward = empty()?;
    ward.rows = all.rows.into_iter().skip(1).take(1).collect();
    answers(
        viewer,
        "LIKE $uid",
        ResponseTemplate::new(200).set_body_json(ward),
    )
    .await;
    let held: Invented = serde_json::from_str(&fixture("party-care.json")?)?;
    let mut memberships = empty()?;
    memberships.rows = held
        .memberships
        .iter()
        .map(|one| Ok(vec![serde_json::to_value(one)?]))
        .collect::<Result<_, serde_json::Error>>()?;
    answers(
        viewer,
        "'member_of'",
        ResponseTemplate::new(200).set_body_json(memberships),
    )
    .await;
    Ok(())
}

/// Answers the query of the changes with the first `count` invented ones,
/// repeated.
async fn serves_changes(viewer: &Viewer, count: usize) -> Result<(), Box<dyn Error>> {
    let held: Vec<Committed> = serde_json::from_str(&fixture("party-commits.json")?)?;
    let mut set = empty()?;
    set.rows = held
        .iter()
        .cycle()
        .take(count)
        .map(|one| {
            one.row
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<_, _>>()?;
    answers(
        viewer,
        CHANGES,
        ResponseTemplate::new(200).set_body_json(set),
    )
    .await;
    Ok(())
}

/// The queries of the changes the viewer sent.
async fn asked(viewer: &Viewer) -> Vec<Asked> {
    let requests = viewer.cdr.received_requests().await.expect("the requests");
    requests
        .iter()
        .filter(|request| request.url.path() == AQL)
        .filter_map(|request| request.body_json::<Asked>().ok())
        .filter(|asked| asked.q.contains(CHANGES))
        .collect()
}

#[tokio::test]
async fn one_query_names_the_members_of_today_the_days_and_the_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_ward(&viewer).await.expect("the CDR answers");
    serves_changes(&viewer, 25).await.expect("the changes");
    let page = viewer
        .app
        .get(format!(
            "/parties/{WARD}/contributions?from=2026-12-14&to=2026-12-20&page=2"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("party.tab", "contributions")
        .equals("party.contributions.days.from", "2026-12-14")
        .equals("party.contributions.days.to", "2026-12-20")
        .equals("party.contributions.changes.value.index", 2)
        .equals("party.contributions.changes.value.more", true)
        .equals(
            "party.contributions.changes.value.rows.0.committer",
            "Dr Pat Example",
        )
        .equals(
            "party.contributions.changes.value.rows.0.name",
            "Vital signs",
        );
    let asked = asked(&viewer).await;
    let [one] = asked.as_slice() else {
        panic!("one query: {asked:?}");
    };
    assert!(one.q.ends_with("LIMIT 25 OFFSET 50"), "{}", one.q);
    let named: Vec<&str> = one
        .query_parameters
        .iter()
        .filter(|(name, _)| name.starts_with('c'))
        .map(|(_, value)| value.as_str())
        .collect();
    // Nine persons are members today, and the ward is asked for itself.
    assert_eq!(named.len(), 10, "{named:?}");
    assert!(named.contains(&WARD) && named.contains(&PERSON));
    // The days are whole days of the site's time zone, the last one included.
    let instant = |name: &str| -> jiff::Timestamp {
        one.query_parameters
            .get(name)
            .and_then(|at| at.parse().ok())
            .expect("an instant")
    };
    let lasted = instant("until").duration_since(instant("from"));
    assert_eq!(lasted, jiff::SignedDuration::from_hours(7 * 24));
}

#[tokio::test]
async fn a_short_page_is_the_last_one() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_ward(&viewer).await.expect("the CDR answers");
    serves_changes(&viewer, 4).await.expect("the changes");
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/contributions"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("party.contributions.changes.value.rows", 4)
        .equals("party.contributions.changes.value.more", false);
}

#[tokio::test]
async fn a_refused_query_is_drawn_with_its_status() {
    for marker in [CHANGES, "'member_of'"] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        answers(&viewer, marker, ResponseTemplate::new(403)).await;
        serves_ward(&viewer).await.expect("the CDR answers");
        let page = viewer
            .app
            .get(format!("/parties/{WARD}/contributions"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        page.assert_inertia()
            .equals("party.header.value.name", "Ward 4")
            .equals("party.contributions.changes.state", "failed")
            .equals("party.contributions.changes.failure.status", 403);
    }
}
