// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access policy's pages over a `wiremock` CDR: each register is a count
//! and a newest commit by demographic AQL, the grants are the policy parties
//! the CDR lets the user read, a role is the Demographic API's read with its
//! versions, and a refusal is drawn with its status or, when the CDR refuses
//! the user, the no-access page.

use std::collections::BTreeMap;
use std::error::Error;

use app::cdr::grants::{ACTS_FOR, AGENTS, ROLES};
use app::cdr::registers::Register;
use laravel::testing::MakesHttpRequests as _;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::demographic::party::Party;
use serde::Deserialize as _;
use wiremock::matchers::{body_partial_json, body_string_contains, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture};

/// Where the CDR answers an ad hoc query.
const AQL: &str = "/ferroehr/rest/openehr/v1/query/aql";

/// The role of the invented policy the role page reads.
pub(super) const ROLE: &str = "3c00cc00-0000-4000-8000-000000000001";

/// The part of an ad hoc query's body a mock matches: its AQL.
#[derive(serde::Serialize)]
struct Asked<'a> {
    q: &'a str,
}

/// What the query that names parties by their ids holds.
const NAMES: &str = "SELECT p FROM PARTY p WHERE p/uid/value LIKE $p0";

/// What the CDR answers for one register.
#[derive(serde::Deserialize)]
struct Held {
    count: ResultSet,
    newest: ResultSet,
}

/// The fixture key of each register.
fn key(register: Register) -> &'static str {
    match register {
        Register::Professionals => "professionals",
        Register::CareUnits => "careUnits",
        Register::Agents => "agents",
    }
}

/// Answers the ad hoc query `aql` with `body`, at `status`.
async fn answers(viewer: &Viewer, aql: &str, status: u16, body: String) {
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_partial_json(Asked { q: aql }))
        .respond_with(ResponseTemplate::new(status).set_body_raw(body, "application/json"))
        .mount(&viewer.cdr)
        .await;
}

/// Answers every register's count and newest commit.
async fn serves_registers(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    let all: BTreeMap<String, Held> = serde_json::from_str(&fixture("registers.json")?)?;
    for register in Register::ALL {
        let held = all.get(key(register)).ok_or("no such register")?;
        answers(
            viewer,
            register.count(),
            200,
            serde_json::to_string(&held.count)?,
        )
        .await;
        answers(
            viewer,
            register.newest(),
            200,
            serde_json::to_string(&held.newest)?,
        )
        .await;
    }
    Ok(())
}

/// Answers the name read of the parties the invented policy names, which
/// asks for them all in one query, with every one of them.
async fn serves_names(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    let named: BTreeMap<String, ResultSet> = serde_json::from_str(&fixture("named-parties.json")?)?;
    let mut all = named.into_values();
    let mut set = all.next().ok_or("no named party")?;
    for more in all {
        set.rows.extend(more.rows);
    }
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(NAMES))
        .respond_with(ResponseTemplate::new(200).set_body_json(set))
        .mount(&viewer.cdr)
        .await;
    Ok(())
}

/// Answers the three lists of the grants page.
async fn serves_grants(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    answers(viewer, ROLES, 200, fixture("grant-roles.json")?).await;
    answers(viewer, AGENTS, 200, fixture("grant-agents.json")?).await;
    answers(viewer, ACTS_FOR, 200, fixture("acts-for.json")?).await;
    serves_names(viewer).await
}

/// Answers the role [`ROLE`] and its versions.
pub(super) async fn serves_role(viewer: &Viewer) -> Result<(), Box<dyn Error>> {
    let roles: ResultSet = serde_json::from_str(&fixture("grant-roles.json")?)?;
    let first = roles
        .rows
        .first()
        .and_then(|row| row.first())
        .ok_or("no role")?;
    let role = Party::deserialize(first)?;
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/role/{ROLE}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(role))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/demographic/versioned_party/{ROLE}/revision_history"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("role-history.json")?, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    serves_names(viewer).await
}

#[tokio::test]
async fn the_access_policy_pages_are_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    for page in [
        "/access-policy/registers".to_owned(),
        "/access-policy/grants".to_owned(),
        format!("/access-policy/grants/{ROLE}"),
    ] {
        viewer.app.get(page).await.assert_redirect_to("/sign-in");
    }
}

#[tokio::test]
async fn each_register_reads_its_entries_and_its_newest_commit() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_registers(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/access-policy/registers")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/Registers")
        .has_count("registers", 3)
        .equals("registers.0.register", "professionals")
        .equals("registers.0.held.value.entries", 4210)
        .equals("registers.0.held.value.changed", "2026-12-22T06:00:00Z")
        .equals("registers.1.register", "careUnits")
        .equals("registers.1.held.value.entries", 38)
        .equals("registers.2.register", "agents")
        .equals("registers.2.held.value.entries", 12);
}

#[tokio::test]
async fn a_register_the_cdr_fails_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let all: BTreeMap<String, Held> =
        serde_json::from_str(&fixture("registers.json").expect("the fixture reads"))
            .expect("the fixture is JSON");
    for register in [Register::Professionals, Register::Agents] {
        let held = &all[key(register)];
        let body = |set: &ResultSet| serde_json::to_string(set).expect("a result set writes");
        answers(&viewer, register.count(), 200, body(&held.count)).await;
        answers(&viewer, register.newest(), 200, body(&held.newest)).await;
    }
    answers(
        &viewer,
        Register::CareUnits.count(),
        500,
        String::from("{}"),
    )
    .await;
    answers(
        &viewer,
        Register::CareUnits.newest(),
        500,
        String::from("{}"),
    )
    .await;
    let page = viewer
        .app
        .get("/access-policy/registers")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("registers.0.held.state", "read")
        .equals("registers.1.held.state", "failed")
        .equals("registers.1.held.failure.kind", "refused")
        .equals("registers.1.held.failure.status", 500)
        .equals("registers.2.held.state", "read");
}

#[tokio::test]
async fn registers_the_cdr_refuses_the_user_show_the_no_access_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/access-policy/registers")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia().component("Error");
}

#[tokio::test]
async fn the_grants_read_each_role_its_performer_and_whether_it_is_in_force() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_grants(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/access-policy/grants")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/Grants")
        .has_count("roles.value.rows", 6)
        .equals("roles.value.capped", false)
        .equals("roles.value.rows.0.id", ROLE)
        .equals("roles.value.rows.0.name", "Ward 4 nurse")
        .equals("roles.value.rows.0.performer.kind", "GROUP")
        .equals("roles.value.rows.0.performer.name", "Ward 4 nursing team")
        .equals("roles.value.rows.0.operations.0", "hold_scopes")
        .equals("roles.value.rows.0.operations.1", "commit_composition")
        .equals("roles.value.rows.0.qualifiers.0.code", "scope")
        .equals("roles.value.rows.0.qualifiers.0.text", "ward4")
        .equals("roles.value.rows.0.qualifiers.0.operation", ())
        .equals("roles.value.rows.0.validity.lower", "2019-01-01")
        .equals("roles.value.rows.0.standing", "inForce")
        .equals("roles.value.rows.4.name", "Locum physician")
        .equals("roles.value.rows.4.standing", "ended")
        .equals("unnamed", None::<u16>);
}

#[tokio::test]
async fn the_system_agents_read_their_client_and_the_providers_they_act_for() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_grants(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get("/access-policy/grants")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .has_count("agents.value.rows", 4)
        .equals("linksCapped", false)
        .equals("agents.value.rows.0.name", "Laboratory interface")
        .equals("agents.value.rows.0.clientId", "svc-lab-interface")
        .equals("agents.value.rows.0.issuer", "https://smart.acme.example")
        .equals("agents.value.rows.0.actsFor.0", "City Lab")
        .equals("agents.value.rows.1.actsFor.0", "Acme Hospital");
}

#[tokio::test]
async fn grants_the_cdr_refuses_the_user_show_the_no_access_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("POST"))
        .and(path(AQL))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/access-policy/grants")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia().component("Error");
}

#[tokio::test]
async fn agents_the_cdr_fails_are_drawn_with_their_status_beside_the_roles() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    answers(
        &viewer,
        ROLES,
        200,
        fixture("grant-roles.json").expect("the fixture reads"),
    )
    .await;
    answers(&viewer, AGENTS, 503, String::from("{}")).await;
    answers(
        &viewer,
        ACTS_FOR,
        200,
        fixture("acts-for.json").expect("the fixture reads"),
    )
    .await;
    serves_names(&viewer).await.expect("the names are served");
    let page = viewer
        .app
        .get("/access-policy/grants")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("roles.state", "read")
        .equals("agents.state", "failed")
        .equals("agents.failure.status", 503);
}

#[tokio::test]
async fn names_the_cdr_fails_leave_the_parties_unnamed_and_say_so() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    answers(
        &viewer,
        ROLES,
        200,
        fixture("grant-roles.json").expect("the fixture reads"),
    )
    .await;
    answers(
        &viewer,
        AGENTS,
        200,
        fixture("grant-agents.json").expect("the fixture reads"),
    )
    .await;
    answers(
        &viewer,
        ACTS_FOR,
        200,
        fixture("acts-for.json").expect("the fixture reads"),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(AQL))
        .and(body_string_contains(NAMES))
        .respond_with(ResponseTemplate::new(500).set_body_raw("{}", "application/json"))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get("/access-policy/grants")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("roles.value.rows.0.performer.name", None::<u16>)
        .equals("unnamed.status", 500);
}

#[tokio::test]
async fn a_role_reads_its_grants_its_performer_and_its_versions() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serves_role(&viewer).await.expect("the CDR answers");
    let page = viewer
        .app
        .get(format!("/access-policy/grants/{ROLE}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/Role")
        .equals("role.value.id", ROLE)
        .equals("role.value.name", "Ward 4 nurse")
        .has_count("role.value.grants", 2)
        .equals("role.value.grants.0.operation", "hold_scopes")
        .equals("role.value.grants.0.qualifiers.0.code", "scope")
        .equals("role.value.grants.0.standing", "inForce")
        .equals("role.value.performer.name", "Ward 4 nursing team")
        .equals("role.value.history.value.versions", 2)
        .equals(
            "role.value.history.value.created.committer",
            "Records office",
        )
        .equals("role.value.history.value.changed.committer", "Sam Example");
}

#[tokio::test]
async fn a_role_the_cdr_refuses_the_user_shows_the_no_access_page() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/access-policy/grants/{ROLE}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_forbidden();
    page.assert_inertia().component("Error");
}

#[tokio::test]
async fn a_role_the_cdr_does_not_hold_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/access-policy/grants/{ROLE}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_not_found();
}

#[tokio::test]
async fn a_role_the_cdr_fails_is_drawn_with_its_status() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!("/access-policy/grants/{ROLE}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("role.state", "failed")
        .equals("role.failure.status", 500);
}
