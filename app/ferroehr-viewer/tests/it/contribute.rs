// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Several changes of a record committed as one contribution over a
//! `wiremock` CDR: the commit is one `POST` of a `NewContribution`
//! (ITS-REST 1.1.0 EHR API) whose new versions name the version each
//! replaces, and a refusal keeps every staged change.
//!
//! The changes are a composition of the CKM vital signs OPT of the corpus, a
//! new version of the invented `composition-version-1.json` and one of the
//! invented `ehr-status.json`.

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use openehr_its::json::to_canonical_value;
use openehr_its::rest::generated::common::{UpdateAudit, UpdateAuditData};
use openehr_its::rest::generated::ehr::{NewContribution, Versionable};
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_term::codes::VersionLifecycleState;
use serde::Serialize;
use wiremock::matchers::{header, method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

use crate::amend::{corrected, stored, untouched, version_in};
use crate::compose::{PERSON, PULSE, TEMPERATURE, UNIT, serve_person, vital_signs};
use crate::support::{ACCESS, BASIC, SESSION_COOKIE, Viewer, fixture, sign_in_account};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The composition version a change replaces.
const VERSION: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1";

/// The status version a change replaces.
const STATUS: &str = "8849182c-82ad-4088-a07f-48ead4180515::example.cdr::3";

/// The page changes are staged on.
fn page() -> String {
    format!("/patients/{EHR}/contributions/new")
}

/// The record's contributions at the CDR.
fn contributions() -> String {
    format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/contribution")
}

/// Answers `GET` at `at`, for the media type `accept` when one is named,
/// with `body`.
async fn answer(viewer: &Viewer, at: &str, accept: Option<&str>, body: String) {
    let mut mock = Mock::given(method("GET")).and(path(at));
    if let Some(accept) = accept {
        mock = mock.and(header("accept", accept));
    }
    mock.respond_with(
        ResponseTemplate::new(200).set_body_raw(body, accept.unwrap_or("application/json")),
    )
    .mount(&viewer.cdr)
    .await;
}

/// Mounts the reads of the page and of every change, the composition's
/// version complete.
async fn serve(viewer: &Viewer) {
    serve_in(viewer, VersionLifecycleState::Complete).await;
}

/// [`serve`] with the composition's version in the lifecycle state `state`.
async fn serve_in(viewer: &Viewer, state: VersionLifecycleState) {
    viewer.serve_record().await.expect("the record's reads");
    let api = "/ferroehr/rest/openehr/v1";
    let object = VERSION.split("::").next().expect("a version id");
    let read = |name: &str| fixture(name).expect("a fixture");
    answer(
        viewer,
        &format!("{api}/definition/template/adl1.4"),
        None,
        read("templates-adl1.4.json"),
    )
    .await;
    for template in ["Vital%20signs", "example.vital_signs.v2"] {
        answer(
            viewer,
            &format!("{api}/definition/template/adl1.4/{template}"),
            Some("application/xml"),
            vital_signs(),
        )
        .await;
    }
    answer(
        viewer,
        &format!("{api}/ehr/{EHR}/versioned_composition/{object}/version/{VERSION}"),
        None,
        version_in(state),
    )
    .await;
    answer(
        viewer,
        &format!("{api}/ehr/{EHR}/ehr_status"),
        None,
        read("ehr-status.json"),
    )
    .await;
    serve_status_state(viewer, VersionLifecycleState::Complete).await;
}

/// Mounts the version of the status in the lifecycle state `state`.
async fn serve_status_state(viewer: &Viewer, state: VersionLifecycleState) {
    let version =
        format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_ehr_status/version/{STATUS}");
    viewer.serve_state(&version, state).await;
}

/// Answers every commit with `status`.
async fn commits_answer(viewer: &Viewer, status: u16) {
    Mock::given(method("POST"))
        .and(path(contributions()))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("content-type", "application/json"))
        .and(header("prefer", "return=representation"))
        .respond_with(ResponseTemplate::new(status))
        .mount(&viewer.cdr)
        .await;
}

/// One staged change as the page posts it.
#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Staged {
    Creation {
        template: &'static str,
        start: &'static str,
        setting: &'static str,
        values: BTreeMap<String, String>,
    },
    Version {
        version: &'static str,
        change_type: &'static str,
        lifecycle: &'static str,
        values: BTreeMap<String, String>,
    },
    Status {
        version: &'static str,
        queryable: bool,
        modifiable: bool,
        namespace: &'static str,
        subject: &'static str,
    },
}

/// The staged changes as the page posts them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Posted {
    description: &'static str,
    change_type: &'static str,
    changes: Vec<Staged>,
}

/// A temperature of `magnitude` Cel.
fn temperature(magnitude: &str) -> BTreeMap<String, String> {
    BTreeMap::from(
        [(TEMPERATURE, magnitude), (UNIT, "Cel")]
            .map(|(key, text)| (key.to_owned(), text.to_owned())),
    )
}

/// A new composition with a temperature of `magnitude` Cel.
fn creation(magnitude: &'static str) -> Staged {
    Staged::Creation {
        template: "Vital signs",
        start: "2026-12-18T10:10:00Z",
        setting: "232",
        values: temperature(magnitude),
    }
}

/// An amendment of the stored version, its temperature corrected and the
/// other inputs as the page fills them.
fn amendment() -> Staged {
    amendment_in("532")
}

/// [`amendment`] committed in the lifecycle state of the code `lifecycle`.
fn amendment_in(lifecycle: &'static str) -> Staged {
    let mut values = untouched(&stored());
    values.extend(temperature("37.9"));
    Staged::Version {
        version: VERSION,
        change_type: "250",
        lifecycle,
        values,
    }
}

/// A status that leaves the queries, its subject kept.
fn status() -> Staged {
    Staged::Status {
        version: STATUS,
        queryable: false,
        modifiable: true,
        namespace: "example.mrn",
        subject: "",
    }
}

/// `changes` under an invented description.
fn posted(changes: Vec<Staged>) -> Posted {
    Posted {
        description: "Night shift handover, reading corrected (geëvalueerd).",
        change_type: "249",
        changes,
    }
}

/// Posts `form` as the signed-in user of `session`.
async fn commit(viewer: &Viewer, session: &str, form: &Posted) -> laravel::testing::TestResponse {
    viewer
        .app
        .post(format!("/patients/{EHR}/contributions"))
        .header("referer", format!("http://localhost{}", page()))
        .json(form)
        .cookie(SESSION_COOKIE, session)
        .await
}

/// The bodies of the commits the CDR received.
async fn committed(viewer: &Viewer) -> Vec<NewContribution> {
    viewer
        .cdr
        .received_requests()
        .await
        .expect("the CDR records its requests")
        .iter()
        .filter(|request| request.url.path() == contributions())
        .map(|request| serde_json::from_slice(&request.body).expect("a NewContribution"))
        .collect()
}

/// The plain audit `audit` is.
fn plain(audit: &UpdateAudit) -> &UpdateAuditData {
    match audit {
        UpdateAudit::UpdateAudit(audit) => audit,
        UpdateAudit::UpdateAttestation(_) => panic!("a commit audit is no attestation"),
    }
}

/// The change type code and the description of `audit`.
fn audited(audit: &UpdateAudit) -> (&str, Option<&str>) {
    let audit = plain(audit);
    (
        &audit.change_type.defining_code.code_string,
        audit.description.as_ref().map(|text| match text {
            DvText::DvText(text) => text.value.as_str(),
            DvText::DvCodedText(coded) => coded.value.as_str(),
        }),
    )
}

#[tokio::test]
async fn the_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer.app.get(page()).await.assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_opens_with_no_change_staged() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    let page = viewer
        .app
        .get(page())
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/NewContribution")
        .equals("templates.state", "read")
        .equals("draft", None::<&str>)
        .equals("changeTypes.0", "250")
        .equals("contributionTypes.0", "249");
}

#[tokio::test]
async fn each_kind_of_change_opens_its_own_form() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    let creation = viewer
        .app
        .get(format!("{}?template=Vital%20signs", page()))
        .cookie(SESSION_COOKIE, &session)
        .await;
    creation
        .assert_inertia()
        .equals("draft.kind", "creation")
        .equals("draft.form.state", "read");
    let version = viewer
        .app
        .get(format!("{}?version={VERSION}", page()))
        .cookie(SESSION_COOKIE, &session)
        .await;
    version
        .assert_inertia()
        .equals("draft.kind", "version")
        .equals("draft.version.value.number", 1)
        .equals("draft.form.state", "read")
        .equals(&format!("draft.form.value.filled.{TEMPERATURE}"), "37.2");
    let status = viewer
        .app
        .get(format!("{}?status=true", page()))
        .cookie(SESSION_COOKIE, &session)
        .await;
    status
        .assert_inertia()
        .equals("draft.kind", "status")
        .equals("draft.status.value.version", STATUS);
}

#[tokio::test]
async fn a_commit_posts_every_change_as_one_contribution() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    commits_answer(&viewer, 201).await;
    let form = posted(vec![creation("37.5"), amendment(), status()]);
    let answer = commit(&viewer, &session, &form).await;
    answer.assert_redirect_to(format!("/patients/{EHR}/contributions"));
    let sent = committed(&viewer).await;
    let [contribution] = sent.as_slice() else {
        panic!("one contribution, not {}", sent.len());
    };
    let description = Some(form.description);
    assert_eq!(audited(&contribution.audit), ("249", description));
    let audits: Vec<_> = contribution
        .versions
        .iter()
        .map(|version| audited(&version.commit_audit))
        .collect();
    assert_eq!(
        audits,
        [
            ("249", description),
            ("250", description),
            ("251", description)
        ]
    );
    let replaced: Vec<_> = contribution
        .versions
        .iter()
        .map(|version| {
            version
                .preceding_version_uid
                .as_ref()
                .map(|uid| uid.value().to_owned())
        })
        .collect();
    assert_eq!(
        replaced,
        [None, Some(VERSION.to_owned()), Some(STATUS.to_owned())]
    );
    assert!(
        contribution.versions.iter().all(|version| version
            .lifecycle_state
            .defining_code
            .code_string
            == "532"),
        "every version is complete"
    );
    let [
        Some(Versionable::Composition(created)),
        Some(Versionable::Composition(amended)),
        Some(Versionable::EhrStatus(changed)),
    ] = [0, 1, 2].map(|index| {
        contribution
            .versions
            .get(index)
            .and_then(|version| version.data.as_ref())
    })
    else {
        panic!("two compositions and a status");
    };
    assert_eq!(created.territory.code_string, "NL");
    assert_eq!(
        to_canonical_value(amended),
        corrected(),
        "the new version holds what the form does not show"
    );
    assert!(!changed.is_queryable, "the status leaves the queries");
    assert!(
        changed.subject.external_ref.is_some(),
        "the status keeps its subject"
    );
}

#[tokio::test]
async fn the_committer_is_the_login_the_token_names() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    commits_answer(&viewer, 201).await;
    commit(&viewer, &session, &posted(vec![status()]))
        .await
        .assert_redirect_to(format!("/patients/{EHR}/contributions"));
    let sent = committed(&viewer).await;
    let audit = plain(&sent.first().expect("one contribution").audit);
    let PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) = &audit.committer
    else {
        panic!("a login is a PARTY_IDENTIFIED");
    };
    let login = party
        .identifiers
        .as_ref()
        .and_then(|ids| ids.iter().next())
        .expect("the login");
    assert!(login.issuer.is_some(), "the provider is the issuer");
    assert_eq!(login.r#type, None);
    assert_eq!(party.name, None);
}

#[tokio::test]
async fn a_version_replaced_meanwhile_keeps_every_change() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    commits_answer(&viewer, 412).await;
    let answer = commit(&viewer, &session, &posted(vec![amendment(), status()])).await;
    answer.assert_invalid_messages(&[("version", "stale")]);
}

#[tokio::test]
async fn a_refused_commit_carries_its_status() {
    for (status, code) in [
        (400, "refused:400"),
        (403, "forbidden:403"),
        (422, "refused:422"),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve(&viewer).await;
        commits_answer(&viewer, status).await;
        let answer = commit(&viewer, &session, &posted(vec![creation("37.5")])).await;
        answer.assert_invalid_messages(&[("cdr", code)]);
    }
}

/// Refuses every commit with `status` and the problem `problem`.
async fn commits_refused(viewer: &Viewer, status: u16, problem: String) {
    let answer = ResponseTemplate::new(status).set_body_raw(problem, "application/problem+json");
    Mock::given(method("POST"))
        .and(path(contributions()))
        .and(header("prefer", "return=representation"))
        .respond_with(answer)
        .mount(&viewer.cdr)
        .await;
}

/// The CDR writes the place of a refused version before its message and
/// before each path. The page names that change: at the value its template does
/// not allow, or by the names of the refused nodes.
#[tokio::test]
async fn a_refused_commit_names_its_change() {
    let invalid = |path: &str| {
        let problem = format!(
            r#"{{"type":"https://ferroehr.eu/docs/latest/using-the-api/problems.html#validation-failed",
                "title":"The content fails validation","status":422,
                "detail":"the content fails validation at 1 path(s)",
                "errors":[{{"path":"{path}","detail":"not a value of the template"}}]}}"#
        );
        (422, problem)
    };
    let unread = String::from(
        r#"{"type":"about:blank","title":"Bad Request","status":400,
            "detail":"versions[1]: missing field `lower_unbounded`"}"#,
    );
    let height = untouched(&stored())
        .into_iter()
        .find_map(|(key, text)| (text == "[ft_i]").then_some(key))
        .expect("the height's unit");
    let unlisted = format!("changes.1.values.{height}");
    for ((status, problem), changes, named) in [
        (
            invalid("versions[1]//content[2]/data"),
            vec![status(), amendment()],
            vec![
                (unlisted.as_str(), "unlisted"),
                ("changes.1.refused", "Height › History"),
            ],
        ),
        // The refusal can be about another value than the one the template does not allow.
        (
            invalid("versions[1]//content[0]/data"),
            vec![status(), amendment()],
            vec![
                (unlisted.as_str(), "unlisted"),
                ("changes.1.refused", "Body temperature › History"),
            ],
        ),
        (
            invalid("versions[0]//no_such_attribute"),
            vec![creation("37.5"), status()],
            vec![("changes.0.refused", "unplaced")],
        ),
        (
            (400, unread),
            vec![creation("37.5"), status()],
            vec![("changes.1.refused", "unplaced")],
        ),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve(&viewer).await;
        commits_refused(&viewer, status, problem).await;
        commit(&viewer, &session, &posted(changes))
            .await
            .assert_invalid_messages(&named);
    }
}

#[tokio::test]
async fn a_refused_field_names_its_change_and_nothing_is_committed() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    commits_answer(&viewer, 201).await;
    let form = posted(vec![status(), creation("warm")]);
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(&format!("changes.1.values.{TEMPERATURE}"), "decimal")]);
    assert!(committed(&viewer).await.is_empty(), "nothing is committed");
}

/// Every number of a contribution is typed as the person's language writes it.
#[tokio::test]
async fn a_dutch_contribution_reads_a_decimal_comma() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    commits_answer(&viewer, 201).await;
    let mut version = amendment();
    if let Staged::Version { values, .. } = &mut version {
        for (key, text) in values.iter_mut() {
            if key.ends_with("|magnitude") {
                *text = text.replace('.', ",");
            }
        }
    }
    let form = posted(vec![creation("37,5"), version]);
    viewer
        .app
        .post(format!("/patients/{EHR}/contributions"))
        .header("referer", format!("http://localhost{}", page()))
        .header("accept-language", "nl")
        .json(&form)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/contributions"));
    let sent = committed(&viewer).await;
    let [contribution] = sent.as_slice() else {
        panic!("one contribution, not {}", sent.len());
    };
    let [_, amended] = contribution.versions.as_slice() else {
        panic!("two versions");
    };
    let Some(Versionable::Composition(amended)) = &amended.data else {
        panic!("a composition");
    };
    assert_eq!(to_canonical_value(amended), corrected());
}

/// A new version in a contribution follows the rules of the edit page.
#[tokio::test]
async fn a_required_value_is_not_cleared_in_a_contribution() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    commits_answer(&viewer, 201).await;
    let mut values = untouched(&stored());
    values.retain(|key, _| ![TEMPERATURE, UNIT].contains(&key.as_str()));
    let form = posted(vec![Staged::Version {
        version: VERSION,
        change_type: "250",
        lifecycle: "532",
        values,
    }]);
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(&format!("changes.0.values.{TEMPERATURE}"), "required")]);
    assert!(committed(&viewer).await.is_empty(), "nothing is committed");
}

/// What the CDR answers of the signed-in user.
#[derive(serde::Deserialize)]
struct Known {
    party: PartyProxy,
}

/// A new composition of a contribution names its composer as one committed
/// alone does, with the `PERSON` the CDR knows.
#[tokio::test]
async fn a_contributions_new_composition_is_composed_by_the_person() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    serve_person(&viewer).await;
    commits_answer(&viewer, 201).await;
    commit(&viewer, &session, &posted(vec![creation("37.5")]))
        .await
        .assert_redirect_to(format!("/patients/{EHR}/contributions"));
    let sent = committed(&viewer).await;
    let version = sent.first().and_then(|sent| sent.versions.first());
    let Some(Versionable::Composition(created)) = version.and_then(|version| version.data.as_ref())
    else {
        panic!("a composition");
    };
    let known: Known = serde_json::from_str(PERSON).expect("a party");
    assert_eq!(*created.composer, known.party);
}

/// ITS-REST 1.1.0 `UPDATE_VERSION.lifecycle_state`: each version of a
/// contribution states its own.
#[tokio::test]
async fn a_corrected_draft_stays_a_draft_in_a_contribution() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_in(&viewer, VersionLifecycleState::Incomplete).await;
    commits_answer(&viewer, 201).await;
    commit(
        &viewer,
        &session,
        &posted(vec![creation("37.5"), amendment_in("553")]),
    )
    .await
    .assert_redirect_to(format!("/patients/{EHR}/contributions"));
    let sent = committed(&viewer).await;
    let states: Vec<_> = sent
        .iter()
        .flat_map(|contribution| &contribution.versions)
        .map(|version| version.lifecycle_state.defining_code.code_string.as_str())
        .collect();
    assert_eq!(states, ["532", "553"]);
}

#[tokio::test]
async fn a_state_that_may_not_follow_is_refused_at_its_change() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    commits_answer(&viewer, 201).await;
    commit(&viewer, &session, &posted(vec![amendment_in("801")]))
        .await
        .assert_invalid_messages(&[("changes.0.lifecycle", "lifecycle")]);
    assert!(committed(&viewer).await.is_empty(), "nothing is committed");
}

#[tokio::test]
async fn a_failed_read_of_a_change_commits_nothing() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    serve_status_state(&viewer, VersionLifecycleState::Complete).await;
    Mock::given(method("GET"))
        .and(path_regex("/ehr_status$"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&viewer.cdr)
        .await;
    commits_answer(&viewer, 201).await;
    commit(&viewer, &session, &posted(vec![status()]))
        .await
        .assert_invalid_messages(&[("cdr", "refused:503")]);
    assert!(committed(&viewer).await.is_empty(), "nothing is committed");
}

#[tokio::test]
async fn a_commit_of_no_change_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    commit(&viewer, &session, &posted(Vec::new()))
        .await
        .assert_invalid_messages(&[("changes", "count")]);
}

#[tokio::test]
async fn a_commit_without_a_description_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    let mut form = posted(vec![status()]);
    form.description = "";
    commit(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[("description", "description")]);
}

/// One answer names the refused values of every change.
#[tokio::test]
async fn a_commit_names_the_refused_values_of_each_change() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer).await;
    commits_answer(&viewer, 201).await;
    let mut version = amendment();
    if let Staged::Version { values, .. } = &mut version {
        values.extend(temperature("hot"));
        values.insert(String::from(PULSE), String::from("fast"));
    }
    commit(&viewer, &session, &posted(vec![creation("warm"), version]))
        .await
        .assert_invalid_messages(&[
            (&format!("changes.0.values.{TEMPERATURE}"), "decimal"),
            (&format!("changes.1.values.{TEMPERATURE}"), "decimal"),
            (&format!("changes.1.values.{PULSE}"), "decimal"),
        ]);
    assert!(committed(&viewer).await.is_empty(), "nothing is committed");
}

/// The one contribution an account that the CDR knows as `party` commits of
/// `changes`.
async fn stated_by_an_account(party: &str, changes: Vec<Staged>) -> NewContribution {
    let viewer = Viewer::offering(true).await.expect("the viewer starts");
    let session = sign_in_account(&viewer, party)
        .await
        .expect("the account signs in");
    serve(&viewer).await;
    Mock::given(method("POST"))
        .and(path(contributions()))
        .and(header("authorization", BASIC))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    commit(&viewer, &session, &posted(changes))
        .await
        .assert_redirect_to(format!("/patients/{EHR}/contributions"));
    committed(&viewer).await.remove(0)
}

/// The CDR refuses a committer named otherwise than the `PERSON` it knows the
/// caller as (`committer_binding`, `a_basic_account_is_named_as_its_person`),
/// so an account states that party and never its user name (#8451).
#[tokio::test]
async fn an_account_bound_to_a_person_commits_as_that_person() {
    let sent = stated_by_an_account(PERSON, vec![creation("37.5"), status()]).await;
    let known: Known = serde_json::from_str(PERSON).expect("the party");
    for audit in std::iter::once(&sent.audit).chain(sent.versions.iter().map(|v| &v.commit_audit)) {
        assert_eq!(plain(audit).committer, known.party);
    }
    let Some(Versionable::Composition(created)) = sent
        .versions
        .first()
        .and_then(|version| version.data.as_ref())
    else {
        panic!("a composition");
    };
    assert_eq!(
        *created.composer, known.party,
        "the composer is the same person"
    );
}

#[tokio::test]
async fn an_account_the_cdr_knows_no_person_of_commits_under_its_name() {
    let sent = stated_by_an_account(r#"{"party":null}"#, vec![status()]).await;
    let PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) =
        &plain(&sent.audit).committer
    else {
        panic!("an account is a PARTY_IDENTIFIED");
    };
    assert_eq!(party.name.as_deref(), Some("synthetic-user"));
    assert_eq!(party.identifiers, None);
}
