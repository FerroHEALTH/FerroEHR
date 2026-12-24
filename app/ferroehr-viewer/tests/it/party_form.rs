// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party form over a `wiremock` CDR: a new party is a `POST` of the
//! Demographic API and its "part of" the `PUT` after it, and an edit is a
//! `PUT` with `If-Match` that keeps what the form does not hold (ITS-REST
//! 1.1.0 Demographic API).

use std::collections::BTreeMap;
use std::error::Error;

use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_term::codes::VersionLifecycleState;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture, serve_party};

/// Where the CDR answers an ad hoc query.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// The Demographic API at the CDR.
const DEMOGRAPHIC: &str = "/ferroehr/rest/openehr/v1/demographic";

/// The invented hospital.
const HOSPITAL: &str = "1f00aa00-0000-4000-8000-000000000001";

/// The invented ward.
const WARD: &str = "1f00aa00-0000-4000-8000-000000000002";

/// The invented laboratory.
const LAB: &str = "1f00aa00-0000-4000-8000-000000000006";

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

/// The invented party at `row`.
fn party(row: usize) -> Result<Party, Box<dyn Error>> {
    let set = set_of(&[row])?;
    let cell = set
        .rows
        .first()
        .and_then(|cells| cells.first())
        .ok_or("no such row")?;
    Ok(serde_json::from_value(serde_json::to_value(cell)?)?)
}

/// Answers the query whose text holds `marker` with the parties at `rows`.
async fn answers(viewer: &Viewer, marker: &str, rows: &[usize]) -> Result<(), Box<dyn Error>> {
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(marker))
        .respond_with(ResponseTemplate::new(200).set_body_json(set_of(rows)?))
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

/// Serves the ward, a complete version, and the name of its hospital.
async fn serve_form(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    serve_form_in(viewer, VersionLifecycleState::Complete).await
}

/// [`serve_form`] with the ward's version in the lifecycle state `state`.
async fn serve_form_in(
    viewer: &Viewer,
    state: VersionLifecycleState,
) -> Result<(), Box<dyn Error>> {
    let version = format!("{DEMOGRAPHIC}/versioned_party/{WARD}/version/{WARD}::example.cdr::3");
    viewer.serve_version(&version, state, &party(1)?).await;
    serve_party(viewer, WARD).await?;
    answers(viewer, "LIKE $p0", &[0]).await
}

/// The form of a new laboratory that is part of the hospital.
fn new_lab() -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("kind", "ORGANISATION".to_owned()),
        ("name", "City Lab".to_owned()),
        ("kindText", "Laboratory".to_owned()),
        ("issuer", "acme.org".to_owned()),
        ("identifier", "LAB-07".to_owned()),
        ("partOf", HOSPITAL.to_owned()),
        ("partOfKind", "ORGANISATION".to_owned()),
    ])
}

/// The ward's form with a new type and address.
fn edited_ward() -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("version", format!("{WARD}::example.cdr::3")),
        ("name", "Ward 4".to_owned()),
        ("kindText", "Day unit".to_owned()),
        ("issuer", "acme.unit".to_owned()),
        ("identifier", "W4".to_owned()),
        ("address", "Building C".to_owned()),
        ("partOf", HOSPITAL.to_owned()),
        ("partOfKind", "ORGANISATION".to_owned()),
    ])
}

#[tokio::test]
async fn the_new_party_form_opens_empty() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let page = viewer
        .app
        .get("/parties/new")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("PartyForm")
        .equals("form.uid", serde_json::Value::Null)
        .equals("form.draft", serde_json::Value::Null);
}

/// The kinds of party the search asks the CDR for, for `sought`, each asked
/// with the term.
async fn kinds_asked(sought: &str) -> Result<Vec<&'static str>, Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    answers(&viewer, "Acme", &[0]).await?;
    let offers = viewer
        .app
        .post("/parties/offers")
        .form([("q", " Acme "), ("sought", sought)])
        .cookie(SESSION_COOKIE, &session)
        .await;
    offers.assert_ok();
    offers.assert_json_path("parties.0.name", "Acme Hospital");
    offers.assert_json_path("failure", serde_json::Value::Null);
    let asked = viewer.cdr.received_requests().await.unwrap_or_default();
    let kinds = ["PERSON", "ORGANISATION", "GROUP", "AGENT", "ROLE", "PARTY"]
        .into_iter()
        .filter(|kind| {
            let root = format!("{kind} p ");
            asked
                .iter()
                .any(|request| String::from_utf8_lossy(&request.body).contains(&root))
        })
        .collect();
    Ok(kinds)
}

/// A role is performed by an actor of any kind and never by a role (RM
/// `ROLE.performer`), and a party is part of an organisation, and a
/// relationship joins any party to another (RM `PARTY_RELATIONSHIP`). A person is a
/// member of a care team or of a unit of an organisation.
#[tokio::test]
async fn a_search_offers_the_kinds_that_fit() {
    assert_eq!(
        kinds_asked("actor").await.expect("an answer"),
        ["PERSON", "ORGANISATION", "GROUP", "AGENT"]
    );
    assert_eq!(
        kinds_asked("organisation").await.expect("an answer"),
        ["ORGANISATION"]
    );
    assert_eq!(
        kinds_asked("party").await.expect("an answer"),
        ["PERSON", "ORGANISATION", "GROUP", "AGENT", "ROLE"]
    );
    assert_eq!(kinds_asked("person").await.expect("an answer"), ["PERSON"]);
    assert_eq!(
        kinds_asked("team").await.expect("an answer"),
        ["ORGANISATION", "GROUP"]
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
    let offers = viewer
        .app
        .post("/parties/offers")
        .form([("q", "person"), ("sought", "actor")])
        .cookie(SESSION_COOKIE, &session)
        .await;
    offers.assert_ok();
    offers.assert_json_path("failure.status", 403);
}

#[tokio::test]
async fn the_edit_form_shows_the_party_and_the_version_it_saves() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/parties/{WARD}/edit"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("PartyForm")
        .equals("form.uid", WARD)
        .equals("form.draft.value.name", "Ward 4")
        .equals("form.draft.value.kindText", "Care unit")
        .equals("form.draft.value.partOf", HOSPITAL)
        .equals("form.draft.value.next", 4);
}

#[tokio::test]
async fn a_new_party_is_created_then_made_part_of_its_organisation() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!("{DEMOGRAPHIC}/organisation")))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_string_contains("LAB-07"))
        .respond_with(ResponseTemplate::new(201).set_body_json(party(5).expect("a party")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("{DEMOGRAPHIC}/organisation/{LAB}")))
        .and(header(
            "if-match",
            format!("\"{LAB}::example.cdr::1\"").as_str(),
        ))
        .and(body_string_contains("Part of"))
        .and(body_string_contains(HOSPITAL))
        .respond_with(ResponseTemplate::new(200).set_body_json(party(5).expect("a party")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/parties/new")
        .header("referer", "http://localhost/parties/new")
        .form(new_lab())
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/parties/{LAB}"));
}

#[tokio::test]
async fn a_party_of_no_kind_is_refused_on_the_form() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let mut form = new_lab();
    form.insert("kind", "PATIENT".to_owned());
    viewer
        .app
        .post("/parties/new")
        .header("referer", "http://localhost/parties/new")
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("kind", "kind")]);
}

#[tokio::test]
async fn a_role_without_a_performer_is_refused_on_the_form() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let mut form = new_lab();
    form.insert("kind", "ROLE".to_owned());
    form.remove("partOf");
    viewer
        .app
        .post("/parties/new")
        .header("referer", "http://localhost/parties/new")
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("partOf", "performer")]);
}

#[tokio::test]
async fn a_party_the_cdr_refuses_carries_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(format!("{DEMOGRAPHIC}/organisation")))
        .respond_with(ResponseTemplate::new(422))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post("/parties/new")
        .header("referer", "http://localhost/parties/new")
        .form(new_lab())
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("cdr", "refused:422")]);
}

#[tokio::test]
async fn an_edit_puts_the_next_version_and_keeps_what_the_form_does_not_hold() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await.expect("the CDR answers");
    Mock::given(method("PUT"))
        .and(path(format!("{DEMOGRAPHIC}/group/{WARD}")))
        .and(header(
            "if-match",
            format!("\"{WARD}::example.cdr::3\"").as_str(),
        ))
        .and(body_string_contains("Day unit"))
        .and(body_string_contains("Building C"))
        .and(body_string_contains("+31 20 555 0104"))
        .and(body_string_contains("Consults"))
        .respond_with(ResponseTemplate::new(200).set_body_json(party(1).expect("a party")))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put(format!("/parties/{WARD}"))
        .header("referer", format!("http://localhost/parties/{WARD}/edit"))
        .form(edited_ward())
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/parties/{WARD}"));
}

/// ITS-REST 1.1.0 overview, "openehr-version and openehr-audit-details": a
/// save that names no state makes the version complete.
#[tokio::test]
async fn an_incomplete_party_stays_incomplete_unless_it_is_completed() {
    for (chosen, code) in [(None, "553"), (Some("532"), "532")] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_form_in(&viewer, VersionLifecycleState::Incomplete)
            .await
            .expect("the CDR answers");
        viewer
            .app
            .get(format!("/parties/{WARD}/edit"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_inertia()
            .equals("form.states.value.lifecycle", "553");
        Mock::given(method("PUT"))
            .and(path(format!("{DEMOGRAPHIC}/group/{WARD}")))
            .and(header(
                "openehr-version",
                format!("lifecycle_state.code_string=\"{code}\"").as_str(),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(party(1).expect("a party")))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        let mut form = edited_ward();
        if let Some(chosen) = chosen {
            form.insert("lifecycle", chosen.to_owned());
        }
        viewer
            .app
            .put(format!("/parties/{WARD}"))
            .header("referer", format!("http://localhost/parties/{WARD}/edit"))
            .form(form)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_redirect_to(format!("/parties/{WARD}"));
    }
}

/// An abandoned party is brought back as incomplete (RM 1.2.0 common,
/// "Version Lifecycle"), which the form asks.
#[tokio::test]
async fn an_abandoned_party_asks_for_the_state_of_its_next_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form_in(&viewer, VersionLifecycleState::Abandoned)
        .await
        .expect("the CDR answers");
    viewer
        .app
        .put(format!("/parties/{WARD}"))
        .header("referer", format!("http://localhost/parties/{WARD}/edit"))
        .form(edited_ward())
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("lifecycle", "lifecycle")]);
}

#[tokio::test]
async fn a_newer_version_of_the_party_keeps_the_input_and_says_so() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await.expect("the CDR answers");
    Mock::given(method("PUT"))
        .and(path(format!("{DEMOGRAPHIC}/group/{WARD}")))
        .respond_with(ResponseTemplate::new(412))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put(format!("/parties/{WARD}"))
        .header("referer", format!("http://localhost/parties/{WARD}/edit"))
        .form(edited_ward())
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

/// The ward's form as it is drawn, with `part_of` as its part of.
fn untouched_ward(part_of: &str) -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("version", format!("{WARD}::example.cdr::3")),
        ("name", "Ward 4".to_owned()),
        ("kindText", "Care unit".to_owned()),
        ("issuer", "acme.unit".to_owned()),
        ("identifier", "W4".to_owned()),
        ("address", "Building B, floor 4".to_owned()),
        ("partOf", part_of.to_owned()),
        ("partOfKind", String::new()),
    ])
}

/// The party the CDR is sent when the ward's form is saved as `form`.
async fn saved(form: BTreeMap<&'static str, String>) -> Result<Party, Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    serve_form(&viewer).await?;
    Mock::given(method("PUT"))
        .and(path(format!("{DEMOGRAPHIC}/group/{WARD}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(party(1)?))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put(format!("/parties/{WARD}"))
        .header("referer", format!("http://localhost/parties/{WARD}/edit"))
        .form(form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/parties/{WARD}"));
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    let sent = received
        .iter()
        .find(|request| request.method.as_str() == "PUT")
        .ok_or("no PUT was sent")?;
    Ok(openehr_its::json::from_canonical_slice(&sent.body)?)
}

#[tokio::test]
async fn the_edit_form_names_the_party_it_is_part_of() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_form(&viewer).await.expect("the CDR answers");
    viewer
        .app
        .get(format!("/parties/{WARD}/edit"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("form.draft.value.partOf", HOSPITAL)
        .equals("form.draft.value.partOfName", "Acme Hospital")
        .has_count("form.draft.value.fixed", 0);
}

#[tokio::test]
async fn a_party_saved_untouched_is_sent_as_it_was_read() {
    let stored = party(1).expect("a party");
    let named = saved(untouched_ward(HOSPITAL)).await.expect("a save");
    assert_eq!(named, stored);
    let unnamed = saved(untouched_ward("")).await.expect("a save");
    assert_eq!(
        unnamed, stored,
        "an answer that names no party removes none"
    );
}

#[tokio::test]
async fn part_of_is_removed_only_when_none_is_chosen() {
    let kept = |party: &Party| format!("{party:?}").matches("Part of").count();
    assert_eq!(kept(&party(1).expect("a party")), 1);
    let without = saved(untouched_ward("none")).await.expect("a save");
    assert_eq!(kept(&without), 0);
}
