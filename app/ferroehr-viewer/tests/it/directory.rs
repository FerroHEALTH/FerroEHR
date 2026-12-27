// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's directory over a `wiremock` CDR: the folder tree, its versions,
//! an edit and a restore, each with the CDR's refusals.

use app::cdr::directory::{COMPOSITIONS, HELD, VERSIONS};
use laravel::testing::MakesHttpRequests as _;
use openehr_term::codes::VersionLifecycleState;
use serde::Serialize;
use wiremock::matchers::{body_partial_json, body_string_contains, header, headers, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{SESSION_COOKIE, Viewer, fixture};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The current version of the invented directory.
const CURRENT: &str = "d9b2c3f4-1a5e-4b7c-8f60-3c4d5e6f7a80::example.cdr::3";

/// An older version of it.
const OLDER: &str = "d9b2c3f4-1a5e-4b7c-8f60-3c4d5e6f7a80::example.cdr::2";

/// The part of a query's body a mock matches.
#[derive(Serialize)]
struct Asked {
    q: &'static str,
}

/// A `200` answer carrying the fixture `name`.
fn answer(name: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(fixture(name).expect("a fixture"), "application/json")
}

/// The directory's address at the CDR, with `below` it.
fn directory(below: &str) -> String {
    format!("/ferroehr/rest/openehr/v1/ehr/{EHR}/directory{below}")
}

/// Mounts the `GET` of `at` with `response`.
async fn serve(viewer: &Viewer, at: String, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(response)
        .mount(&viewer.cdr)
        .await;
}

/// Mounts the state of the directory's current version (QUERY AQL 1.1).
async fn serve_current(viewer: &Viewer, state: VersionLifecycleState) {
    let set = format!(r#"{{"q":"","rows":[["{CURRENT}","{}"]]}}"#, state.code());
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_string_contains("v/lifecycle_state"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(set, "application/json"))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
}

/// Mounts the record's header, the directory's versions and the names of the
/// record's compositions.
async fn serve_around(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    let held = format!(r#"{{"q":"","rows":[["{CURRENT}"]]}}"#);
    for (query, response) in [
        (
            HELD,
            ResponseTemplate::new(200).set_body_raw(held, "application/json"),
        ),
        (VERSIONS, answer("directory-versions.json")),
    ] {
        Mock::given(method("POST"))
            .and(path("/ferroehr/rest/openehr/v1/query/aql"))
            .and(body_partial_json(Asked { q: query }))
            .respond_with(response)
            .with_priority(1)
            .mount(&viewer.cdr)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .and(body_partial_json(Asked { q: COMPOSITIONS }))
        .respond_with(answer("directory-compositions.json"))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
}

/// One folder of an edit.
#[derive(Serialize)]
struct Edited {
    key: Option<&'static str>,
    name: &'static str,
    depth: usize,
}

/// An edit as the editor posts it.
#[derive(Serialize)]
struct Edit {
    version: &'static str,
    folders: Vec<Edited>,
    reason: &'static str,
}

/// The edit that renames the letters and moves them up.
fn renamed() -> Edit {
    Edit {
        version: CURRENT,
        folders: vec![
            Edited {
                key: Some("1"),
                name: "Letters",
                depth: 1,
            },
            Edited {
                key: Some("0"),
                name: "Episodes",
                depth: 1,
            },
        ],
        reason: "Letters first",
    }
}

#[tokio::test]
async fn the_directory_page_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!("/patients/{EHR}/directory"))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn the_page_draws_the_tree_its_references_and_its_versions() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_around(&viewer).await;
    serve(&viewer, directory(""), answer("directory.json")).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/directory?folder=0.0"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Directory")
        .equals("folder", "0.0")
        .equals("older", false)
        .equals("directory.value.number", 3)
        .has_count("directory.value.folders", 5)
        .equals("directory.value.folders.2.name", "Admission 16 Dec 2026")
        .equals(
            "directory.value.folders.2.references.0.name",
            "Admission note",
        )
        .equals(
            "directory.value.folders.2.references.1.name",
            "Multidisciplinary discharge summary with the medication reconciliation",
        )
        .equals(
            "directory.value.folders.2.references.0.draft",
            Option::<String>::None,
        )
        .equals("directory.value.folders.2.references.1.draft", "incomplete")
        .equals(
            "directory.value.folders.4.references.0.name",
            Option::<String>::None,
        )
        .has_count("revisions.value", 3)
        .equals("revisions.value.0.number", 3);
}

#[tokio::test]
async fn an_older_version_is_read_by_its_id() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_around(&viewer).await;
    serve(
        &viewer,
        directory(&format!("/{OLDER}")),
        answer("directory.json"),
    )
    .await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/directory?version={OLDER}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("older", true)
        .has_count("directory.value.folders", 5);
}

#[tokio::test]
async fn a_record_without_a_directory_or_with_a_deleted_one_draws_none() {
    for status in [404, 204] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_around(&viewer).await;
        serve(&viewer, directory(""), ResponseTemplate::new(status)).await;
        let page = viewer
            .app
            .get(format!("/patients/{EHR}/directory"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        page.assert_inertia()
            .equals("directory.state", "read")
            .equals("directory.value", Option::<String>::None);
    }
}

#[tokio::test]
async fn a_directory_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_around(&viewer).await;
    serve(&viewer, directory(""), ResponseTemplate::new(403)).await;
    let page = viewer
        .app
        .get(format!("/patients/{EHR}/directory"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("directory.state", "failed")
        .equals("directory.failure.status", 403);
}

#[tokio::test]
async fn an_edit_is_saved_over_the_version_it_was_opened_from() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer, VersionLifecycleState::Complete).await;
    serve(
        &viewer,
        directory(&format!("/{CURRENT}")),
        answer("directory.json"),
    )
    .await;
    Mock::given(method("PUT"))
        .and(path(directory("")))
        .and(header("if-match", format!("\"{CURRENT}\"").as_str()))
        // NOTE: wiremock splits a header value at its commas, so the two pairs are matched apart.
        .and(headers(
            "openehr-audit-details",
            vec![
                "change_type.code_string=\"251\"",
                "description.value=\"Letters first\"",
            ],
        ))
        .and(body_string_contains("Letters"))
        // The letters keep the reference the editor never posted.
        .and(body_string_contains("c1a4e0d2-7b35-4f86-9d10-2e5f8a6b3c03"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .put(format!("/patients/{EHR}/directory"))
        .json(renamed())
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/directory"));
}

#[tokio::test]
async fn a_refused_save_names_its_reason() {
    for (status, field, code) in [
        (412, "version", "stale"),
        (422, "cdr", "refused:422"),
        (403, "cdr", "forbidden:403"),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        serve_current(&viewer, VersionLifecycleState::Complete).await;
        serve(
            &viewer,
            directory(&format!("/{CURRENT}")),
            answer("directory.json"),
        )
        .await;
        Mock::given(method("PUT"))
            .and(path(directory("")))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(&viewer.cdr)
            .await;
        viewer
            .app
            .put(format!("/patients/{EHR}/directory"))
            .header(
                "referer",
                format!("http://localhost/patients/{EHR}/directory/edit"),
            )
            .header("x-inertia", "true")
            .json(renamed())
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_invalid_messages(&[(field, code)]);
    }
}

#[tokio::test]
async fn a_folder_without_a_name_is_refused_before_the_write() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve(
        &viewer,
        directory(&format!("/{CURRENT}")),
        answer("directory.json"),
    )
    .await;
    let edit = Edit {
        folders: vec![Edited {
            key: None,
            name: " ",
            depth: 1,
        }],
        ..renamed()
    };
    viewer
        .app
        .put(format!("/patients/{EHR}/directory"))
        .header(
            "referer",
            format!("http://localhost/patients/{EHR}/directory/edit"),
        )
        .header("x-inertia", "true")
        .json(&edit)
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("folders.0.name", "unnamed")]);
}

#[tokio::test]
async fn an_older_version_is_restored_as_a_new_one_without_its_uid() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_current(&viewer, VersionLifecycleState::Incomplete).await;
    serve(
        &viewer,
        directory(&format!("/{OLDER}")),
        answer("directory.json"),
    )
    .await;
    Mock::given(method("PUT"))
        .and(path(directory("")))
        .and(header("if-match", format!("\"{CURRENT}\"").as_str()))
        // The directory was a draft, and stays one.
        .and(header(
            "openehr-version",
            "lifecycle_state.code_string=\"553\"",
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .post(format!("/patients/{EHR}/directory/restore"))
        .form([("version", CURRENT), ("restore", OLDER)])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!("/patients/{EHR}/directory"));
    let written = viewer
        .cdr
        .received_requests()
        .await
        .expect("the requests are recorded")
        .into_iter()
        .find(|request| request.method.as_str() == "PUT")
        .expect("the write");
    let body = String::from_utf8(written.body).expect("a text body");
    assert!(!body.contains("OBJECT_VERSION_ID"), "{body}");
}

/// An edit without its folders would remove them all, so it is refused (#8309).
#[tokio::test]
async fn an_edit_that_leaves_the_folders_out_is_refused() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .put(format!("/patients/{EHR}/directory"))
        .header(
            "referer",
            format!("http://localhost/patients/{EHR}/directory"),
        )
        .json(
            [("version", CURRENT), ("reason", "Example")]
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>(),
        )
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid(&["folders"]);
}
