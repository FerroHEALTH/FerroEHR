// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One composition over a `wiremock` CDR: a version is its `ORIGINAL_VERSION`
//! beside the revision history, the versions page reads the version picked
//! and the one before it, and a document is read in the format its `Accept`
//! names (ITS-REST 1.1.0 EHR API).

use laravel::testing::MakesHttpRequests as _;
use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{ACCESS, SESSION_COOKIE, Viewer, fixture, imported};

/// The invented EHR.
const EHR: &str = "7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821";

/// The invented versioned composition.
const OBJECT: &str = "8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f";

/// The CDR's path of the version `number` of the invented composition.
fn version_path(number: u32) -> String {
    format!(
        "/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_composition/{OBJECT}/version/{OBJECT}::example.cdr::{number}"
    )
}

/// Mounts the reads beside a version: the record's header and queries, and
/// the revision history.
async fn serve_beside(viewer: &Viewer) {
    viewer.serve_record().await.expect("the record's reads");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_composition/{OBJECT}/revision_history"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("revision-history.json").expect("a fixture"),
            "application/json",
        ))
        .mount(&viewer.cdr)
        .await;
    Mock::given(method("POST"))
        .and(path("/ferroehr/rest/openehr/v1/query/aql"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture("record-compositions.json").expect("a fixture"),
            "application/json",
        ))
        .with_priority(10)
        .mount(&viewer.cdr)
        .await;
}

/// Mounts the version `number` of the invented composition.
async fn serve_version(viewer: &Viewer, number: u32) {
    Mock::given(method("GET"))
        .and(path(version_path(number)))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            fixture(&format!("composition-version-{number}.json")).expect("a fixture"),
            "application/json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
}

/// A legal mark knows a composition by its versioned object alone, and the
/// lists of an archived record do not name it, so its newest version is opened.
#[tokio::test]
async fn a_composition_known_by_its_object_opens_at_its_newest_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    viewer
        .app
        .get(format!("/patients/{EHR}/compositions/{OBJECT}/latest"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2"
        ));
}

/// The CDR's answer on the object is the page's: none held, or not for this
/// user.
#[tokio::test]
async fn an_object_the_cdr_does_not_open_says_why() {
    for (answered, shown) in [(404, 404), (403, 403), (500, 502)] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        Mock::given(method("GET"))
            .and(path(format!(
                "/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_composition/{OBJECT}/revision_history"
            )))
            .respond_with(ResponseTemplate::new(answered))
            .mount(&viewer.cdr)
            .await;
        viewer.serve_record().await.expect("the record's reads");
        viewer
            .app
            .get(format!("/patients/{EHR}/compositions/{OBJECT}/latest"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_status(shown);
    }
}

#[tokio::test]
async fn a_composition_is_behind_the_sign_in() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2"
        ))
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn a_version_is_drawn_with_its_commit_and_its_canonical_json() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_version(&viewer, 2).await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Composition")
        .equals("composition.state", "read")
        .equals("composition.value.name", "Vital signs")
        .equals("composition.value.number", 2)
        .equals("composition.value.commit.change", "modification")
        .equals("composition.value.commit.committer", "Sam Example")
        .equals("composition.value.lifecycle", "complete")
        .equals("composition.value.signed", false)
        .equals("revisions.value.0.number", 2)
        .equals("revisions.value.1.commit.committer", "Lee Sample")
        .has_count("nearby.value", 8);
}

#[tokio::test]
async fn a_path_that_names_no_version_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    viewer
        .app
        .get(format!("/patients/{EHR}/compositions/{OBJECT}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_version_the_cdr_does_not_hold_is_not_found() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    Mock::given(method("GET"))
        .and(path(version_path(7)))
        .respond_with(ResponseTemplate::new(404))
        .mount(&viewer.cdr)
        .await;
    viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::7"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_version_the_cdr_refuses_is_drawn_as_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    Mock::given(method("GET"))
        .and(path(version_path(2)))
        .respond_with(ResponseTemplate::new(403))
        .mount(&viewer.cdr)
        .await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("composition.state", "failed")
        .equals("composition.failure.status", 403)
        .equals("revisions.state", "read");
}

#[tokio::test]
async fn the_versions_page_reads_the_version_picked_and_the_one_before() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_version(&viewer, 2).await;
    serve_version(&viewer, 1).await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2/versions"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Record/Versions")
        .equals("uid", format!("{OBJECT}::example.cdr::2"))
        .equals("version.value.number", 2)
        .equals("revisions.value.0.before", "1")
        .equals("revisions.value.1.before", Option::<String>::None)
        .equals("previous.value.number", 1)
        .equals("previous.value.commit.change", "creation")
        .has_count("revisions.value", 2);
}

#[tokio::test]
async fn the_first_version_has_none_before_it() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_version(&viewer, 1).await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::1/versions"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("version.value.number", 1)
        .equals("previous", Option::<String>::None);
}

#[tokio::test]
async fn a_document_is_read_in_the_format_its_accept_names() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition/{OBJECT}::example.cdr::2"
        )))
        .and(header("accept", "application/openehr.wt.flat+json"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"vital_signs/pulse/rate|magnitude":104}"#,
            "application/openehr.wt.flat+json",
        ))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2/document?format=flat"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("text", r#"{"vital_signs/pulse/rate|magnitude":104}"#);
}

#[tokio::test]
async fn a_document_the_cdr_refuses_answers_its_failure() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(406))
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2/document?format=structured"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json_path("failure.status", 406);
    answer.assert_json_path("failure.kind", "refused");
}

/// The system the invented composition was received from.
const SENDER: &str = "records.example-hospital-north.org";

/// Mounts the version `number` of the invented composition as one received
/// from [`SENDER`].
async fn serve_imported(viewer: &Viewer, number: u32) {
    let original = fixture(&format!("composition-version-{number}.json"))
        .expect("a fixture")
        .replace("example.cdr", SENDER);
    Mock::given(method("GET"))
        .and(path(version_path(number).replace("example.cdr", SENDER)))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(imported(&original).expect("a version"), "application/json"),
        )
        .mount(&viewer.cdr)
        .await;
}

/// Answers the revision history of the invented composition with the versions
/// `ids`, each `{system}::{tree}`, the oldest first.
async fn serve_history(viewer: &Viewer, ids: &[&str]) {
    let one = fixture("revision-history.json").expect("a fixture");
    let mut history: RevisionHistory = serde_json::from_str(&one).expect("a history");
    let first = history.items.first().cloned().expect("a revision");
    history.items = ids
        .iter()
        .map(|id| {
            let mut item = first.clone();
            item.version_id = format!("{OBJECT}::{id}").parse().expect("a version id");
            item
        })
        .collect::<Vec<_>>()
        .try_into()
        .expect("at least one");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/versioned_composition/{OBJECT}/revision_history"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(&history))
        .with_priority(1)
        .mount(&viewer.cdr)
        .await;
}

/// Mounts the invented version 2 under the id `{system}::{tree}`, made from
/// the version `before`.
async fn serve_as(viewer: &Viewer, id: &str, before: &str) {
    let held = fixture("composition-version-2.json")
        .expect("a fixture")
        .replace("example.cdr::1", before)
        .replace("example.cdr::2", id);
    Mock::given(method("GET"))
        .and(path(version_path(2).replace("example.cdr::2", id)))
        .respond_with(ResponseTemplate::new(200).set_body_raw(held, "application/json"))
        .mount(&viewer.cdr)
        .await;
}

/// A received composition that is changed here gets a branch (BASE 1.2.0,
/// `VERSION_TREE_ID`), whose first version follows the received one.
#[tokio::test]
async fn a_version_on_a_branch_has_the_received_one_before_it() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let received = format!("{SENDER}::1");
    serve_history(
        &viewer,
        &[&received, "example.cdr::1.1.1", "example.cdr::1.1.2"],
    )
    .await;
    serve_beside(&viewer).await;
    serve_imported(&viewer, 1).await;
    serve_as(&viewer, "example.cdr::1.1.1", &received).await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::1.1.1/versions"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("version.value.tree", "1.1.1")
        .equals("previous.value.uid", format!("{OBJECT}::{received}"))
        .equals("revisions.value.0.tree", "1.1.2")
        .equals("revisions.value.0.before", "1.1.1")
        .equals("revisions.value.1.before", "1")
        .equals("revisions.value.2.before", Option::<String>::None);
}

/// A version received later lacks the change made here, until a version names
/// that change as the one before it.
#[tokio::test]
async fn a_composition_says_which_change_its_newest_version_lacks() {
    let received = format!("{SENDER}::1");
    let later = format!("{SENDER}::2");
    for (before, left_out) in [(received.as_str(), 1), ("example.cdr::1.1.2", 0)] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        let history = [
            &received,
            "example.cdr::1.1.1",
            "example.cdr::1.1.2",
            &later,
        ];
        serve_history(&viewer, &history).await;
        serve_beside(&viewer).await;
        serve_as(&viewer, &later, before).await;
        let page = viewer
            .app
            .get(format!("/patients/{EHR}/compositions/{OBJECT}::{later}"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        page.assert_ok();
        let shown = page.assert_inertia();
        shown.has_count("leftOut", left_out);
        if left_out == 1 {
            shown
                .equals("leftOut.0.tree", "1.1.2")
                .equals("leftOut.0.uid", format!("{OBJECT}::example.cdr::1.1.2"));
        }
    }
}

// RM 1.2.0 common, IMPORTED_VERSION: its commit audit is its own, distinct from that of its item.
#[tokio::test]
async fn a_version_received_from_another_system_opens_with_both_audits() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_imported(&viewer, 2).await;
    let page = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::{SENDER}::2"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("composition.state", "read")
        .equals("composition.value.name", "Vital signs")
        .equals("composition.value.lifecycle", "complete")
        .equals(
            "composition.value.commit.committer",
            "Record exchange of Example Hospital",
        )
        .equals("composition.value.commit.committed", "2026-12-19T08:20:00Z")
        .equals("composition.value.original.commit.committer", "Sam Example")
        .equals(
            "composition.value.original.commit.committed",
            "2026-12-18T11:05:00Z",
        )
        .equals("composition.value.original.system", SENDER);
}

#[tokio::test]
async fn a_version_written_here_has_no_original_beside_it() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_version(&viewer, 1).await;
    viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::1"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("composition.value.original", ());
}

#[tokio::test]
async fn two_versions_received_from_another_system_are_compared() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_imported(&viewer, 1).await;
    serve_imported(&viewer, 2).await;
    viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::{SENDER}::2/versions"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("version.value.number", 2)
        .equals("version.value.original.system", SENDER)
        .equals("previous.state", "read")
        .equals("previous.value.number", 1);
}

#[tokio::test]
async fn the_edit_form_and_a_contribution_open_a_received_version() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    serve_beside(&viewer).await;
    serve_imported(&viewer, 2).await;
    let uid = format!("{OBJECT}::{SENDER}::2");
    for (page, version) in [
        (format!("compositions/{uid}/edit"), "version"),
        (format!("contributions/new?version={uid}"), "draft.version"),
    ] {
        viewer
            .app
            .get(format!("/patients/{EHR}/{page}"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_inertia()
            .equals(&format!("{version}.state"), "read")
            .equals(&format!("{version}.value.uid"), uid.as_str())
            .equals(&format!("{version}.value.name"), "Vital signs")
            .equals(&format!("{version}.value.lifecycle"), "532");
    }
}

/// Each list of a record reads the newest version of a composition, so it says
/// which change made here that version lacks, and says nothing once a version
/// follows the change.
#[tokio::test]
async fn the_lists_of_a_record_say_which_change_a_newest_version_lacks() {
    let later = format!("{SENDER}::2");
    let newest = |uid: &str| format!(r#"{{"rows":[["{OBJECT}::{uid}","Vital signs"]]}}"#);
    let branched = format!(
        r#"{{"rows":[["{OBJECT}::example.cdr::1.1.2"],["{OBJECT}::example.cdr::1.1.1"]]}}"#
    );
    for (uid, before, left_out) in [
        (later.as_str(), format!("{SENDER}::1"), 1),
        (later.as_str(), "example.cdr::1.1.2".to_owned(), 0),
        ("example.cdr::1.1.2", "example.cdr::1.1.1".to_owned(), 0),
    ] {
        let viewer = Viewer::start().await.expect("the viewer starts");
        let (session, _) = viewer.sign_in().await.expect("the user signs in");
        viewer
            .serve_queried(&["LIKE '*::*::*.*'"], branched.as_str())
            .await;
        viewer
            .serve_queried(
                &["SELECT v/uid/value, c/name/value", "$object0"],
                newest(uid),
            )
            .await;
        serve_as(&viewer, uid, &before).await;
        serve_beside(&viewer).await;
        for page in ["", "/problems", "/medication", "/results", "/compositions"] {
            let answer = viewer
                .app
                .get(format!("/patients/{EHR}{page}"))
                .cookie(SESSION_COOKIE, &session)
                .await;
            answer.assert_ok();
            let shown = answer.assert_inertia();
            shown
                .equals("leftOut.state", "read")
                .equals("leftOut.value.more", false)
                .has_count("leftOut.value.rows", left_out);
            if left_out == 1 {
                shown
                    .equals("leftOut.value.rows.0.name", "Vital signs")
                    .has_count("leftOut.value.rows.0.branches", 1)
                    .equals("leftOut.value.rows.0.branches.0.tree", "1.1.2");
            }
        }
    }
}

/// The address of an image the CDR keeps in its object store.
const IMAGE: &str = "s3://media/9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

/// What the page is answered for the image `uri` of a composition whose expanded read
/// holds one of `media_type` with `data`, which is JSON, and has `notices`.
async fn opened(media_type: &str, data: &str, notices: &str) -> laravel::testing::TestResponse {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    let version: serde_json::Value =
        serde_json::from_str(&fixture("composition-version-2.json").expect("the fixture"))
            .expect("JSON");
    let mut composition = version["data"].clone();
    composition["feeder_audit"] = serde_json::json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "feeder" },
        "original_content": {
            "_type": "DV_MULTIMEDIA",
            "media_type": { "_type": "CODE_PHRASE", "code_string": media_type,
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "IANA_media-types" } },
            "size": 3,
            "uri": { "_type": "DV_URI", "value": IMAGE },
        },
    });
    if !data.is_empty() {
        composition["feeder_audit"]["original_content"]["data"] = serde_json::json!(data);
    }
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/openehr/v1/ehr/{EHR}/composition/{OBJECT}::example.cdr::2"
        )))
        .and(query_param("expand_multimedia", "true"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(&composition)
                .insert_header("ferroehr-notices", notices),
        )
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .post(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2/image"
        ))
        .cookie(SESSION_COOKIE, &session)
        .json(&serde_json::json!({ "uri": IMAGE }))
        .await;
    answer.assert_ok();
    answer
}

#[tokio::test]
async fn an_opened_image_is_answered_with_its_bytes() {
    let answer = opened("image/png", "AAEC", "").await;
    answer.assert_json_path("src", "data:image/png;base64,AAEC");
    answer.assert_json_path("lost", false);
}

#[tokio::test]
async fn an_opened_image_the_store_has_lost_is_answered_as_lost() {
    let answer = opened(
        "image/png",
        "",
        "archived=2026-12-18T10:42:00Z, image-missing=1",
    )
    .await;
    answer.assert_json_path("src", Option::<String>::None);
    answer.assert_json_path("lost", true);
    answer.assert_json_path("failure", Option::<String>::None);
}

/// The CDR counts no image of another bucket, so nobody knows that this one is lost.
#[tokio::test]
async fn an_opened_image_the_cdr_does_not_count_is_not_called_lost() {
    let answer = opened("image/png", "", "").await;
    answer.assert_json_path("src", Option::<String>::None);
    answer.assert_json_path("lost", false);
    answer.assert_json_path("failure", Option::<String>::None);
}

/// A document of another kind never reaches the page as an image.
#[tokio::test]
async fn a_file_that_is_no_image_a_page_draws_is_not_answered() {
    let answer = opened("image/svg+xml", "AAEC", "").await;
    answer.assert_json_path("src", Option::<String>::None);
    answer.assert_json_path("lost", false);
}

#[tokio::test]
async fn the_images_a_version_was_stored_without_are_told() {
    let viewer = Viewer::start().await.expect("the viewer starts");
    let (session, _) = viewer.sign_in().await.expect("the user signs in");
    Mock::given(method("GET"))
        .and(path(format!(
            "/ferroehr/rest/extensions/v1/ehr/{EHR}/composition/{OBJECT}::example.cdr::2/notices"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "version_uid": format!("{OBJECT}::example.cdr::2"),
            "notices": [
                { "kind": "not-checked", "counted": true, "path": "/content[at0001]" },
                { "kind": "image-missing", "counted": true, "uri": IMAGE },
            ],
        })))
        .expect(1)
        .mount(&viewer.cdr)
        .await;
    let answer = viewer
        .app
        .get(format!(
            "/patients/{EHR}/compositions/{OBJECT}::example.cdr::2/missing-images"
        ))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_ok();
    answer.assert_json(&serde_json::json!([IMAGE]));
}
