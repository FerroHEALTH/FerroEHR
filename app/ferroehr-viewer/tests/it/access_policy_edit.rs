// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access policy's edit over a `wiremock` CDR: the form, the review of
//! what it changes, and the commit through `PUT
//! extensions/v1/admin/access_policy` with the version it replaces.

use std::error::Error;

use laravel::testing::{MakesHttpRequests as _, TestResponse};
use openehr_rm::draft::access_control::access_control::access_policy::AccessPolicy;
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use serde::Serialize;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The policy's resource.
const POLICY: &str = "/ferroehr/rest/extensions/v1/admin/access_policy";

/// The version in force of the fixture.
const LIVE: &str = "a3f0c9d2-5e1b-4a7c-8d6e-2b9f0c1d3e45::example.cdr::2";

/// The fixture's classification with a name of a real length.
const LONG: &str = "Reports of the multidisciplinary consultation on sexual health and abuse";

/// The restriction of the patient's view the fixture holds.
const RESTRICTION: &str = "Accessor roles withheld";

/// A row of the form, with the fields of the list it stands in.
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct Row {
    #[serde(skip_serializing_if = "Option::is_none")]
    kept: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    archetype: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    level: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effect: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    identifier: Option<&'static str>,
}

/// A row that keeps the stored item at `place`.
fn kept(place: usize, name: Option<&'static str>) -> Row {
    Row {
        kept: Some(place),
        name,
        ..Row::default()
    }
}

/// The form as the page posts it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Posted {
    version: &'static str,
    care_required: bool,
    grace: &'static str,
    self_declared: &'static str,
    purpose_required: bool,
    justifications: Vec<Row>,
    classifications: Vec<Row>,
    concealed: Vec<&'static str>,
    rules: Vec<Row>,
    catalogue: Vec<Row>,
    restrictions: Vec<Row>,
    in_union: bool,
    log_period: &'static str,
}

/// The policy in force of the fixture.
fn stored() -> Result<AccessPolicy, Box<dyn Error>> {
    let history: Vec<OriginalVersion<AccessPolicy>> =
        serde_json::from_str(&fixture("access-policy-history.json")?)?;
    history
        .into_iter()
        .next()
        .and_then(|version| version.data)
        .ok_or_else(|| "the fixture holds no policy".into())
}

/// The form over the version in force with nothing changed.
fn posted() -> Posted {
    Posted {
        version: LIVE,
        care_required: false,
        grace: "P14D",
        self_declared: "",
        purpose_required: false,
        justifications: vec![kept(0, None), kept(1, None)],
        classifications: vec![kept(0, Some("Mental health notes")), kept(1, Some(LONG))],
        concealed: vec!["V"],
        rules: Vec::new(),
        catalogue: Vec::new(),
        restrictions: vec![kept(0, Some(RESTRICTION))],
        in_union: true,
        log_period: "P5Y",
    }
}

/// A viewer with a signed-in user over the two stored versions.
async fn start() -> Result<(Viewer, String), Box<dyn Error>> {
    let viewer = Viewer::start().await?;
    let (session, _) = viewer.sign_in().await?;
    viewer.serve_fixtures().await?;
    Mock::given(method("GET"))
        .and(path(format!("{POLICY}/history")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(fixture("access-policy-history.json")?, "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
    Ok((viewer, session))
}

/// Commits `form` as the user of `session`.
async fn commit(viewer: &Viewer, session: &str, form: &Posted) -> TestResponse {
    viewer
        .app
        .put("/access-policy")
        .header("referer", "http://localhost/access-policy/edit")
        .json(form)
        .cookie(SESSION_COOKIE, session)
        .await
}

/// Answers every commit with `status`, and expects `calls` of them.
async fn answer_commits(viewer: &Viewer, status: u16, calls: u64) {
    Mock::given(method("PUT"))
        .and(path(POLICY))
        .respond_with(ResponseTemplate::new(status))
        .expect(calls)
        .mount(&viewer.cdr)
        .await;
}

#[tokio::test]
async fn the_form_opens_on_the_version_in_force() {
    let (viewer, session) = start().await.expect("the viewer starts");
    let page = viewer
        .app
        .get("/access-policy/edit")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/PolicyEdit")
        .equals("policy.value.uid", LIVE)
        .equals("policy.value.concealedCodes.0", "V")
        .equals("choices.kinds.0", "consent")
        .equals("review", serde_json::Value::Null);
}

#[tokio::test]
async fn a_review_draws_the_change_and_commits_nothing() {
    let (viewer, session) = start().await.expect("the viewer starts");
    answer_commits(&viewer, 200, 0).await;
    let mut form = posted();
    form.grace = "P30D";
    let page = viewer
        .app
        .post("/access-policy/edit")
        .json(&form)
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Access/PolicyEdit")
        .equals("review.0.member", "relationship_grace")
        .equals("review.0.was.0.value", "P14D")
        .equals("review.0.now.0.value", "P30D");
}

#[tokio::test]
async fn a_commit_changes_the_edited_member_and_names_the_version_it_replaces() {
    let (viewer, session) = start().await.expect("the viewer starts");
    let mut expected = stored().expect("a policy");
    expected.care_relationship_required = true;
    Mock::given(method("PUT"))
        .and(path(POLICY))
        .and(header("if-match", format!("\"{LIVE}\"").as_str()))
        .and(body_json(&expected))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let mut form = posted();
    form.care_required = true;
    commit(&viewer, &session, &form)
        .await
        .assert_redirect_to("/access-policy");
}

#[tokio::test]
async fn an_unchanged_form_commits_nothing() {
    let (viewer, session) = start().await.expect("the viewer starts");
    answer_commits(&viewer, 200, 0).await;
    commit(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[("changes", "none")]);
}

#[tokio::test]
async fn a_form_over_an_older_version_is_stale() {
    let (viewer, session) = start().await.expect("the viewer starts");
    answer_commits(&viewer, 200, 0).await;
    let mut form = posted();
    form.version = "a3f0c9d2-5e1b-4a7c-8d6e-2b9f0c1d3e45::example.cdr::1";
    form.care_required = true;
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

#[tokio::test]
async fn a_commit_another_write_overtook_is_stale() {
    let (viewer, session) = start().await.expect("the viewer starts");
    answer_commits(&viewer, 412, 1).await;
    let mut form = posted();
    form.care_required = true;
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("version", "stale")]);
}

#[tokio::test]
async fn a_commit_without_the_grant_carries_its_status() {
    let (viewer, session) = start().await.expect("the viewer starts");
    answer_commits(&viewer, 403, 1).await;
    let mut form = posted();
    form.care_required = true;
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("cdr", "403")]);
}

#[tokio::test]
async fn a_policy_the_cdr_refuses_carries_its_status() {
    let (viewer, session) = start().await.expect("the viewer starts");
    answer_commits(&viewer, 422, 1).await;
    let mut form = posted();
    form.log_period = "P1Y";
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("cdr", "422")]);
}

#[tokio::test]
async fn a_period_of_another_form_is_refused() {
    let (viewer, session) = start().await.expect("the viewer starts");
    let mut form = posted();
    form.grace = "two weeks";
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("grace", "period")]);
}

#[tokio::test]
async fn an_item_kept_twice_is_refused() {
    let (viewer, session) = start().await.expect("the viewer starts");
    let mut form = posted();
    form.justifications = vec![kept(0, None), kept(0, None)];
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("justifications", "row")]);
}

#[tokio::test]
async fn a_classification_of_no_archetype_is_refused() {
    let (viewer, session) = start().await.expect("the viewer starts");
    let mut form = posted();
    form.classifications.push(Row {
        name: Some("Sexual health"),
        archetype: Some("sexual health"),
        level: Some("R"),
        ..Row::default()
    });
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("classifications", "row")]);
}

#[tokio::test]
async fn a_restriction_that_permits_is_refused() {
    let (viewer, session) = start().await.expect("the viewer starts");
    let mut form = posted();
    form.catalogue.push(Row {
        name: Some("No research"),
        kind: Some("restriction"),
        effect: Some("permit"),
        identifier: Some("1.2.3.4"),
        ..Row::default()
    });
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("catalogue", "row")]);
}

#[tokio::test]
async fn an_added_rule_is_reviewed_by_its_name() {
    let (viewer, session) = start().await.expect("the viewer starts");
    let mut form = posted();
    form.rules.push(Row {
        name: Some("No export"),
        effect: Some("deny"),
        ..Row::default()
    });
    let page = viewer
        .app
        .post("/access-policy/edit")
        .json(&form)
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("review.0.member", "rules")
        .equals("review.0.item", "No export")
        .equals("review.0.was", Vec::<()>::new());
}
