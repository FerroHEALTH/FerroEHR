// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party form over a stored role that holds a code its template does not
//! allow: the CDR refuses every save of it until the code is changed or left
//! out (#8278).

#![expect(
    clippy::disallowed_types,
    reason = "the party of a save is compared as canonical JSON"
)]

use std::collections::BTreeMap;

use laravel::testing::MakesHttpRequests as _;
use openehr_term::codes::VersionLifecycleState;
use serde::Serialize;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The Demographic API at the CDR.
const DEMOGRAPHIC: &str = "/ferroehr/rest/openehr/v1/demographic";

/// The invented role.
const ROLE: &str = "1f00aa00-0000-4000-8000-000000000071";

/// The party that performs it.
const PERFORMER: &str = "1f00aa00-0000-4000-8000-000000000001";

/// The key of the element that holds the code.
const CREDENTIAL: &str = "/capabilities/0/credentials/items/0";

/// The template of the role, whose credentials element asks one of two codes
/// and which `optional` lets a role go without. A mandatory element is in a
/// container that is mandatory too: an absent one is asked for no node.
fn template(optional: bool) -> String {
    let opt = fixture("role-template.opt").expect("a fixture");
    if optional {
        return opt;
    }
    let node = opt.find("<node_id>at0031</node_id>").expect("the element");
    let (before, after) = opt.split_at(node);
    let (rest, occurrences) = before
        .rsplit_once("<lower>0</lower>")
        .expect("its occurrences");
    let (outer, existence) = rest
        .rsplit_once("<lower>0</lower>")
        .expect("the existence of its container");
    format!("{outer}<lower>1</lower>{existence}<lower>1</lower>{occurrences}{after}")
}

/// The stored role, its level a code its template does not list.
fn role() -> Value {
    serde_json::from_str(&fixture("role-refused.json").expect("a fixture")).expect("a role")
}

/// The role's form as the page posts it.
#[derive(Serialize)]
struct Posted {
    version: String,
    name: &'static str,
    address: &'static str,
    #[serde(rename = "partOf")]
    part_of: &'static str,
    replaced: BTreeMap<&'static str, &'static str>,
    cleared: Vec<&'static str>,
}

/// The form with a new address.
fn posted() -> Posted {
    Posted {
        version: format!("{ROLE}::example.cdr::3"),
        name: "Triage nurse",
        address: "Building C",
        part_of: PERFORMER,
        replaced: BTreeMap::new(),
        cleared: Vec::new(),
    }
}

/// Serves the stored role and, when given, its template.
async fn serve(viewer: &Viewer, template: Option<String>) {
    let mut version: Value =
        serde_json::from_str(&fixture("party-version.json").expect("a fixture"))
            .expect("a version");
    version["uid"] = role()["uid"].clone();
    version["data"] = role();
    Mock::given(method("GET"))
        .and(path(format!(
            "{DEMOGRAPHIC}/versioned_party/{ROLE}/version"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(version))
        .mount(&viewer.cdr)
        .await;
    let state = format!("{DEMOGRAPHIC}/versioned_party/{ROLE}/version/{ROLE}::example.cdr::3");
    viewer
        .serve_version(&state, VersionLifecycleState::Complete, &role())
        .await;
    if let Some(template) = template {
        Mock::given(method("GET"))
            .and(path(
                "/ferroehr/rest/openehr/v1/definition/template/adl1.4/Example%20role.v1",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_raw(template, "application/xml"))
            .mount(&viewer.cdr)
            .await;
    }
}

/// Answers a save of the role with `answer`.
async fn save_answers(viewer: &Viewer, answer: ResponseTemplate) {
    Mock::given(method("PUT"))
        .and(path(format!("{DEMOGRAPHIC}/role/{ROLE}")))
        .respond_with(answer)
        .mount(&viewer.cdr)
        .await;
}

/// The parties the CDR was sent.
async fn sent(viewer: &Viewer) -> Vec<Value> {
    let requests = viewer.cdr.received_requests().await.unwrap_or_default();
    requests
        .iter()
        .filter(|request| request.method.as_str() == "PUT")
        .map(|request| serde_json::from_slice(&request.body).expect("a party"))
        .collect()
}

async fn save(viewer: &Viewer, session: &str, form: &Posted) -> laravel::testing::TestResponse {
    viewer
        .app
        .put(format!("/parties/{ROLE}"))
        .header("referer", format!("http://localhost/parties/{ROLE}/edit"))
        .json(form)
        .cookie(SESSION_COOKIE, session)
        .await
}

#[tokio::test]
async fn the_form_offers_what_the_template_allows_for_a_refused_code() {
    for optional in [false, true] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve(&viewer, Some(template(optional))).await;
        let page = viewer
            .app
            .get(format!("/parties/{ROLE}/edit"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        page.assert_inertia().equals(
            "form.draft.value.refused",
            json!([{
                "key": CREDENTIAL,
                "names": ["Qualification", "Level"],
                "held": "Retired level (at0099)",
                "offers": [
                    { "value": "at0040", "label": "Basic" },
                    { "value": "at0041", "label": "Advanced" },
                ],
                "clearable": optional,
            }]),
        );
    }
}

/// The address is changed and the code with it, and every other part goes
/// back as it was stored.
#[tokio::test]
async fn a_party_with_a_refused_code_is_saved_once_the_code_is_replaced() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer, Some(template(false))).await;
    save_answers(&viewer, ResponseTemplate::new(200).set_body_json(role())).await;
    let mut form = posted();
    form.replaced.insert(CREDENTIAL, "at0041");
    save(&viewer, &session, &form)
        .await
        .assert_redirect_to(format!("/parties/{ROLE}"));
    let mut expected = role();
    for (at, value) in [
        (
            "/contacts/0/addresses/0/details/items/0/value/value",
            json!("Building C"),
        ),
        (
            "/capabilities/0/credentials/items/0/value",
            json!({
                "_type": "DV_CODED_TEXT", "value": "Advanced",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                    "code_string": "at0041",
                },
            }),
        ),
    ] {
        *expected.pointer_mut(at).expect("the role holds it") = value;
    }
    assert_eq!(sent(&viewer).await, [expected]);
}

#[tokio::test]
async fn a_refused_code_is_left_out_where_the_template_allows_it() {
    for (optional, saved) in [(true, true), (false, false)] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve(&viewer, Some(template(optional))).await;
        save_answers(&viewer, ResponseTemplate::new(200).set_body_json(role())).await;
        let mut form = posted();
        form.cleared.push(CREDENTIAL);
        let answer = save(&viewer, &session, &form).await;
        if saved {
            answer.assert_redirect_to(format!("/parties/{ROLE}"));
            let sent = sent(&viewer).await;
            let party = sent.first().expect("one save");
            assert!(party.pointer(CREDENTIAL).is_none(), "the element is gone");
        } else {
            answer.assert_invalid_messages(&[(&format!("refused.{CREDENTIAL}"), "refused")]);
            assert!(sent(&viewer).await.is_empty(), "nothing is sent");
        }
    }
}

/// A code nobody chose stays as it is stored, a code outside the list is
/// refused before the CDR is asked, and the CDR's own refusal names the node.
#[tokio::test]
async fn a_refused_save_names_the_node_and_changes_nothing_unasked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer, None).await;
    let refusal = json!({
        "type": "https://ferroehr.eu/docs/latest/using-the-api/problems.html#validation-failed",
        "title": "The content fails validation",
        "status": 422,
        "detail": "the content fails validation at 2 path(s)",
        "errors": [
            {
                "path": "/capabilities[at0003]/credentials[at0030]/items[at0031]/value",
                "detail": "the code is not in the list",
            },
            {
                "path": "/contacts[at0200]/addresses[at0201]/details[at0202]/items[at0203]/value",
                "detail": "the text is too long",
            },
        ],
    });
    save_answers(
        &viewer,
        ResponseTemplate::new(422).set_body_raw(refusal.to_string(), "application/problem+json"),
    )
    .await;
    save(&viewer, &session, &posted())
        .await
        .assert_invalid_messages(&[
            ("cdr", "refused:422"),
            ("address", "refused"),
            (
                "places",
                "Qualification › Level: the code is not in the list\n\
                 Contact › Location › Address: the text is too long",
            ),
        ]);
    let sent = sent(&viewer).await;
    let party = sent.first().expect("one save");
    assert_eq!(party.pointer(CREDENTIAL), role().pointer(CREDENTIAL));
}

#[tokio::test]
async fn a_code_the_template_does_not_list_is_refused_before_the_cdr_is_asked() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(&viewer, Some(template(true))).await;
    let mut form = posted();
    form.replaced.insert(CREDENTIAL, "at0077");
    save(&viewer, &session, &form)
        .await
        .assert_invalid_messages(&[(&format!("refused.{CREDENTIAL}"), "refused")]);
    assert!(sent(&viewer).await.is_empty(), "nothing is sent");
}
