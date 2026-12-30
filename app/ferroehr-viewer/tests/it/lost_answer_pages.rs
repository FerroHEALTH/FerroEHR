// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Each page that replaces a version, over a `wiremock` CDR that holds a newer one.
//!
//! The write is built from the version the page names, and the page says that
//! it is saved only when the newer version is that write: its content, its
//! change type and its reason. Any other one is a newer version. The
//! composition's cases stand beside its form, in `amend`.

#![expect(
    clippy::disallowed_types,
    reason = "the CDR's answers are built from the canonical JSON fixtures"
)]

use app::cdr::directory::{HELD, VERSIONS};
use app::cdr::party_name::party_name;
use app::views::party_form::Draft;
use laravel::testing::{MakesHttpRequests as _, TestResponse};
use openehr_its::json::from_canonical_value;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_term::codes::VersionLifecycleState;
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::care::{CONTRIBUTION, serve_care};
use crate::lost_answer::{USER, document, lose_the_answer, serve, succession};
use crate::support::{SESSION_COOKIE, Viewer};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The CDR's two APIs.
const API: &str = "/ferroehr/rest/openehr/v1";
const EXTENSIONS: &str = "/ferroehr/rest/extensions/v1";

/// The care relationship, the ward and a person of the invented records.
const CARE: &str = "1e5f2a96-3b7c-4d8e-9f01-a2b3c4d5e6f7";
const WARD: &str = "1f00aa00-0000-4000-8000-000000000002";
const PERSON: &str = "1f00aa00-0000-4000-8000-000000000004";

/// The reason every form that asks one gives.
const REASON: &str = "Asked on the phone";

/// One page's write of the version after the one it was drawn from.
#[derive(Clone)]
struct Save {
    /// The page's address and the verb it is sent with.
    page: String,
    verb: &'static str,
    /// What the form posts, its version left out.
    form: Value,
    /// The version the page was drawn from.
    shown: Value,
    /// Where the CDR takes the next version, and where it serves them.
    at: String,
    versions: String,
    /// Where the CDR serves the latest version, empty when AQL reads it.
    latest: String,
    /// Whether a contribution commits the next version.
    contributed: bool,
    /// Whether the query for a version of the access settings shows it.
    queried: bool,
    /// The change type and the reason of the write's audit.
    audit: (&'static str, Option<&'static str>),
    /// The page a save opens.
    opens: String,
}

impl Save {
    /// The id of the version the page was drawn from.
    fn replaces(&self) -> &str {
        self.shown["uid"]["value"].as_str().expect("a version id")
    }

    /// The id of the version after it.
    fn next(&self) -> String {
        let (object, number) = self.replaces().rsplit_once("::").expect("a version id");
        let number: u32 = number.parse().expect("a version number");
        format!("{object}::{}", number + 1)
    }

    /// `content` as the version after the one shown holds it.
    fn after(&self, mut content: Value) -> Value {
        content["uid"] = json!({"_type": "OBJECT_VERSION_ID", "value": self.next()});
        content
    }
}

/// The access form, which keeps the directives at `kept` of `shown`.
fn access(shown: Value, kept: &[usize]) -> Save {
    let rows: Vec<Value> = kept
        .iter()
        .map(|&position| {
            let directive = &shown["settings"]["directives"][position];
            json!({
                "kept": position,
                "name": directive["name"]["value"],
                "emergency": directive["emergency_override"],
            })
        })
        .collect();
    Save {
        page: format!("/patients/{EHR}/access"),
        verb: "PUT",
        form: json!({"directives": rows, "reason": REASON}),
        shown,
        latest: format!("{EXTENSIONS}/ehr/{EHR}/ehr_access"),
        at: format!("{API}/ehr/{EHR}/contribution"),
        versions: format!("{EXTENSIONS}/ehr/{EHR}/versioned_ehr_access"),
        contributed: true,
        queried: true,
        audit: ("251", Some(REASON)),
        opens: format!("/patients/{EHR}/access"),
    }
}

/// The status sheet, which switches updates off and leaves the subject id
/// empty.
fn status() -> Save {
    let at = format!("{API}/ehr/{EHR}/ehr_status");
    Save {
        page: format!("/patients/{EHR}/status"),
        verb: "PUT",
        form: json!({
            "queryable": true, "modifiable": false, "namespace": "example.mrn", "subject": "",
            "reason": REASON,
        }),
        shown: document("ehr-status.json"),
        latest: at.clone(),
        at,
        versions: format!("{API}/ehr/{EHR}/versioned_ehr_status"),
        contributed: false,
        queried: true,
        audit: ("251", Some(REASON)),
        opens: format!("/patients/{EHR}/status"),
    }
}

/// The directory editor, which renames the first folder.
fn directory() -> Save {
    let at = format!("{API}/ehr/{EHR}/directory");
    Save {
        page: format!("/patients/{EHR}/directory"),
        verb: "PUT",
        form: json!({
            "folders": [{"key": "0", "name": "Renamed", "depth": 1}],
            "reason": REASON,
        }),
        shown: document("directory.json"),
        latest: at.clone(),
        at,
        versions: format!("{API}/ehr/{EHR}/directory"),
        contributed: false,
        queried: true,
        audit: ("251", Some(REASON)),
        opens: format!("/patients/{EHR}/directory"),
    }
}

/// The form of the invented party `uid`, its class at `segment`, with
/// another address and its identifier as `identifier`.
fn party(uid: &str, segment: &str, identifier: &str) -> Save {
    let mut rows = document("parties.json");
    let shown = rows["rows"]
        .as_array_mut()
        .expect("the rows")
        .iter_mut()
        .map(|row| row[0].take())
        .find(|party| {
            party["uid"]["value"]
                .as_str()
                .is_some_and(|version| version.starts_with(uid))
        })
        .expect("the party");
    let held: Party = from_canonical_value(&shown).expect("a PARTY");
    let draft = Draft::of(&held);
    let versions = format!("{API}/demographic/versioned_party/{uid}");
    Save {
        page: format!("/parties/{uid}"),
        verb: "PUT",
        form: json!({
            "name": party_name(&held),
            "kindText": draft.kind_text,
            "issuer": draft.issuer,
            "identifier": identifier,
            "address": "Building C",
        }),
        shown,
        at: format!("{API}/demographic/{segment}/{uid}"),
        latest: format!("{versions}/version"),
        versions,
        contributed: false,
        queried: true,
        audit: ("251", None),
        opens: format!("/parties/{uid}"),
    }
}

/// The care relationship's sheet with another last day, or its end.
fn care(end: bool) -> Save {
    let page = format!("/patients/{EHR}/care/{CARE}");
    Save {
        page: if end {
            format!("{page}/end")
        } else {
            page.clone()
        },
        verb: if end { "POST" } else { "PUT" },
        form: if end {
            json!({})
        } else {
            json!({
                "role": "ATND", "roleText": "Attending physician",
                "roleTerminology": "HL7_ParticipationType",
                "from": "2026-12-16", "until": "2027-01-31",
            })
        },
        shown: document("care-relationships.json")[0].take(),
        at: CONTRIBUTION.to_owned(),
        versions: format!("{EXTENSIONS}/demographic/versioned_party_relationship/{CARE}"),
        latest: String::new(),
        contributed: true,
        queried: true,
        audit: ("251", None),
        opens: page,
    }
}

/// The write of every page.
fn saves() -> Vec<Save> {
    vec![
        access(document("ehr-access.json"), &[0, 2]),
        Save {
            queried: false,
            ..access(document("ehr-access.json"), &[0, 2])
        },
        status(),
        directory(),
        party(WARD, "group", "W4"),
        party(PERSON, "person", ""),
        care(false),
        care(true),
    ]
}

/// How the CDR answers the write.
#[derive(Clone, Copy)]
enum Answered {
    /// It commits without its answer and refuses the repeat.
    Lost,
    /// It refuses it, the page being sent again after both answers were lost.
    Refused,
}

/// Mounts the two queries that read the versions of the directory: `held`, a
/// version with its folders, and every version `history` lists.
async fn serve_directory_versions(viewer: &Viewer, held: &str, history: &Value) {
    let rows: Vec<Value> = history["items"]
        .as_array()
        .expect("the items")
        .iter()
        .map(|item| {
            let audit = &item["audits"][0];
            json!([
                item["version_id"]["value"],
                audit["system_id"],
                audit["time_committed"],
                audit["committer"],
                audit["change_type"]["value"],
                audit["change_type"]["defining_code"]["code_string"],
                audit["description"],
                null,
            ])
        })
        .collect();
    for (query, rows) in [(HELD, json!([[held]])), (VERSIONS, json!(rows))] {
        Mock::given(method("POST"))
            .and(path(format!("{API}/query/aql")))
            .and(body_partial_json(json!({ "q": query })))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "q": "", "rows": rows })),
            )
            .with_priority(1)
            .mount(&viewer.cdr)
            .await;
    }
}

/// The answer to `save` over a CDR whose latest version is `held`, which the
/// user committed right after the one the page shows with the audit `audit`,
/// and the content the write sent.
async fn over(
    save: &Save,
    held: &Value,
    audit: (&str, Option<&str>),
    answered: Answered,
) -> (TestResponse, Value) {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer.serve_record().await.expect("the record's reads");
    if save.latest.is_empty() {
        serve_care(&viewer, &json!([held])).await;
    } else {
        if !save.queried {
            // The form's version is the current one until the save lands.
            Mock::given(method("GET"))
                .and(path(&save.latest))
                .respond_with(ResponseTemplate::new(200).set_body_json(&save.shown))
                .up_to_n_times(1)
                .with_priority(1)
                .mount(&viewer.cdr)
                .await;
        }
        serve(&viewer, &save.latest, held).await;
    }
    let verb = if save.contributed { "POST" } else { "PUT" };
    let subject = format!("{API}/ehr/{EHR}/ehr_status");
    serve(&viewer, &subject, &document("ehr-status.json")).await;
    let next = save.next();
    for (uid, content) in [(save.replaces(), &save.shown), (next.as_str(), held)] {
        let at = format!("{}/version/{uid}", save.versions);
        viewer
            .serve_version(&at, VersionLifecycleState::Complete, content)
            .await;
        serve(&viewer, &format!("{}/{uid}", save.at), content).await;
        if save.queried {
            viewer
                .serve_access_version(uid, VersionLifecycleState::Complete, content)
                .await;
            viewer
                .serve_queried_state(uid, VersionLifecycleState::Complete)
                .await;
        } else {
            viewer
                .serve_queried(&["CONTAINS EHR_ACCESS a", uid], r#"{"q":"","rows":[]}"#)
                .await;
        }
    }
    let login = (viewer.provider.uri(), USER);
    let history = succession(save.replaces(), &next, audit, (&login.0, login.1));
    serve(
        &viewer,
        &format!("{}/revision_history", save.versions),
        &history,
    )
    .await;
    serve_directory_versions(&viewer, save.replaces(), &history).await;
    match answered {
        Answered::Lost => lose_the_answer(&viewer, verb, &save.at, 412).await,
        Answered::Refused => {
            Mock::given(method(verb))
                .and(path(&save.at))
                .respond_with(ResponseTemplate::new(412))
                .expect(1)
                .mount(&viewer.cdr)
                .await;
        }
    }
    // An end closes the period on the day it is asked, so every case asks it on one day.
    let now: jiff::Timestamp = "2026-12-22T10:00:00Z".parse().expect("a moment");
    viewer.app.travel_to(now);
    let mut form = save.form.clone();
    form["version"] = json!(save.replaces());
    let request = match save.verb {
        "POST" => viewer.app.post(&save.page),
        _ => viewer.app.put(&save.page),
    };
    let answer = request
        .header("referer", "http://localhost/patients")
        .json(&form)
        .cookie(SESSION_COOKIE, &session)
        .await;
    let received = viewer.cdr.received_requests().await.unwrap_or_default();
    let sent = received
        .iter()
        .find(|request| request.method.as_str() == verb && request.url.path() == save.at)
        .unwrap_or_else(|| panic!("{} sends no write", save.page));
    let mut sent: Value = serde_json::from_slice(&sent.body).expect("the content sent");
    if save.contributed {
        sent = sent["versions"][0]["data"].take();
    }
    (answer, sent)
}

/// The content `save` sends, whatever version the CDR holds.
async fn sent(save: &Save) -> Value {
    let held = save.after(save.shown.clone());
    over(save, &held, save.audit, Answered::Refused).await.1
}

#[tokio::test]
async fn a_save_whose_answers_were_lost_is_saved_on_every_page() {
    for save in saves() {
        let held = save.after(sent(&save).await);
        for answered in [Answered::Lost, Answered::Refused] {
            let (answer, _) = over(&save, &held, save.audit, answered).await;
            answer.assert_redirect_to(&save.opens);
        }
    }
}

#[tokio::test]
async fn the_same_content_with_another_change_type_is_not_this_save() {
    for save in saves() {
        let held = save.after(sent(&save).await);
        let (answer, _) = over(&save, &held, ("250", save.audit.1), Answered::Refused).await;
        answer.assert_invalid_messages(&[("version", "stale")]);
    }
}

#[tokio::test]
async fn the_same_content_for_another_reason_is_not_this_save() {
    for save in saves() {
        if save.audit.1.is_none() {
            continue;
        }
        let held = save.after(sent(&save).await);
        for reason in [Some("Another reason"), None] {
            let (answer, _) = over(&save, &held, ("251", reason), Answered::Refused).await;
            answer.assert_invalid_messages(&[("version", "stale")]);
        }
    }
}

#[tokio::test]
async fn another_version_of_the_user_is_a_newer_one() {
    for save in saves() {
        let held = save.after(save.shown.clone());
        let (answer, _) = over(&save, &held, save.audit, Answered::Refused).await;
        answer.assert_invalid_messages(&[("version", "stale")]);
    }
}

/// Two tabs over settings with two directives of one name and one emergency
/// override: the other tab removed the first, and this one keeps the first and
/// removes the second. The position it posts names the first of the version it
/// was drawn from, and in the latest version the second.
#[tokio::test]
async fn a_kept_directive_is_the_one_the_form_showed() {
    let mut shown = document("ehr-access.json");
    let first = shown["settings"]["directives"][0].clone();
    let code = |directive: &Value| {
        directive["data"][0]["sensitivities"][0]["defining_code"]["code_string"].clone()
    };
    let mut second = first.clone();
    second["data"][0]["sensitivities"][0]["defining_code"]["code_string"] = json!("SUD");
    shown["settings"]["directives"] = json!([first, second]);
    let save = access(shown.clone(), &[0]);
    let mut held = shown;
    held["settings"]["directives"] = json!([second]);
    let held = save.after(held);
    let (answer, sent) = over(&save, &held, save.audit, Answered::Refused).await;
    answer.assert_invalid_messages(&[("version", "stale")]);
    let kept = &sent["settings"]["directives"];
    assert_eq!(kept.as_array().map(Vec::len), Some(1));
    assert_eq!(code(&kept[0]), code(&first));
}

/// An empty subject id keeps the one the sheet showed, whatever another tab
/// saved since.
#[tokio::test]
async fn an_empty_subject_id_keeps_the_one_the_sheet_showed() {
    let save = status();
    let mut held = save.after(sent(&save).await);
    held["subject"]["external_ref"]["id"]["value"] = json!("SYN-111-2222");
    let (answer, sent) = over(&save, &held, save.audit, Answered::Refused).await;
    answer.assert_invalid_messages(&[("version", "stale")]);
    let id = |status: &Value| status["subject"]["external_ref"]["id"]["value"].clone();
    assert_eq!(id(&sent), id(&save.shown));
}

/// The form shows the end of a person's identifier alone and posts it empty,
/// which keeps the one it showed.
#[tokio::test]
async fn an_empty_identifier_keeps_the_one_the_form_showed() {
    let save = party(PERSON, "person", "");
    let other = |content: &Value| {
        let content = content.to_string();
        assert!(content.contains("SYN-EMP-0931"), "the person's identifier");
        content.replace("SYN-EMP-0931", "SYN-EMP-7777")
    };
    let held = other(&save.after(sent(&save).await));
    let held: Value = serde_json::from_str(&held).expect("the party");
    let (answer, sent) = over(&save, &held, save.audit, Answered::Refused).await;
    answer.assert_invalid_messages(&[("version", "stale")]);
    assert!(sent.to_string().contains("SYN-EMP-0931"), "{}", save.page);
}
