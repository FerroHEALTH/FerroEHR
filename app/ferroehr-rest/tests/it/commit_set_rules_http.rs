// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an EHR holds one of, and what an update keeps, on every way in.
//!
//! A FOLDER hierarchy of one root is created once (CNF
//! `master08-func_tc_ehr_contribution` §`commit_contribution` E.2). A
//! persistent COMPOSITION of one template is created once (CNF master07
//! `create_composition-same_opt_twice`, master08 `two_commits_second_creation`;
//! CNF itself calls that rule under debate in the SEC). An update keeps the
//! template of the version it follows: no specification governs this, our own
//! design. ITS-REST overview §openehr-version has `POST` and `PUT` run as the
//! CONTRIBUTION does, so one rule holds for all three.

#![expect(
    clippy::disallowed_methods,
    reason = "a test holds a row on a raw pool connection, outside any request"
)]

use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};

use crate::common::{self, BASE, create_ehr, etag_uid, req, send};
use crate::composition_validation_http::{item_narrowing_composition, item_narrowing_opt};

const FIRST: &str = "cnf.tpl.problem_list";
const SECOND: &str = "cnf.tpl.medication_list";

fn coded(code: &str, value: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": value,
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
            "code_string": code } })
}

/// A FOLDER root of the archetype `concept` named `name`.
fn folder(concept: &str, name: &str) -> Value {
    let archetype = format!("openEHR-EHR-FOLDER.{concept}.v1");
    json!({
        "_type": "FOLDER",
        "archetype_node_id": archetype,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0"
        },
        "name": { "_type": "DV_TEXT", "value": name }
    })
}

/// A COMPOSITION of `template` in the category `category`.
fn composition(template: &str, category: (&str, &str)) -> Value {
    let item = json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "item" },
        "archetype_node_id": "at0004",
        "value": { "_type": "DV_TEXT", "value": "x" }
    });
    let mut composition = item_narrowing_composition(template, &item);
    composition["category"] = coded(category.0, category.1);
    composition
}

fn persistent(template: &str) -> Value {
    composition(template, ("431", "persistent"))
}

fn audit(code: &str, value: &str) -> Value {
    json!({ "change_type": coded(code, value),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "Tester" } })
}

fn creation(data: &Value) -> Value {
    json!({ "_type": "ORIGINAL_VERSION", "commit_audit": audit("249", "creation"),
        "lifecycle_state": coded("532", "complete"), "data": data })
}

fn after(
    preceding: &str,
    change: (&str, &str),
    state: (&str, &str),
    data: Option<&Value>,
) -> Value {
    let mut member = json!({ "_type": "ORIGINAL_VERSION",
        "commit_audit": audit(change.0, change.1),
        "lifecycle_state": coded(state.0, state.1),
        "preceding_version_uid": { "_type": "OBJECT_VERSION_ID", "value": preceding } });
    if let Some(data) = data {
        member["data"] = data.clone();
    }
    member
}

fn modification(preceding: &str, data: &Value) -> Value {
    after(
        preceding,
        ("251", "modification"),
        ("532", "complete"),
        Some(data),
    )
}

fn deletion(preceding: &str) -> Value {
    after(preceding, ("523", "deleted"), ("523", "deleted"), None)
}

/// Posts `body` to `path` of the EHR: the status, the version it names and
/// what it says.
async fn post(app: &Router, ehr: &str, path: &str, body: &Value) -> (StatusCode, String, String) {
    let request = req("POST", format!("{BASE}/ehr/{ehr}/{path}"))
        .json(body.to_string())
        .build();
    let (status, headers, said) = send(app, request).await;
    let uid = if headers.contains_key("etag") {
        etag_uid(&headers)
    } else {
        String::new()
    };
    (status, uid, said)
}

/// Commits `members` in one CONTRIBUTION.
async fn commit(app: &Router, ehr: &str, members: &[Value]) -> (StatusCode, String) {
    let set = json!({ "_type": "CONTRIBUTION", "versions": members,
        "audit": audit("249", "creation") });
    let (status, _, said) = post(app, ehr, "contribution", &set).await;
    (status, said)
}

/// The live objects of `kind` in the store, and its versions in all.
async fn stored(db: &testkit::TestDb, kind: &str) -> (i64, i64) {
    sqlx::query_as(
        "SELECT count(DISTINCT v.vo_id) FILTER ( \
                  WHERE h.trunk_head_sys_version = v.sys_version AND v.lifecycle_state <> '523'), \
                count(*) \
         FROM clinical.version v JOIN clinical.vo_head h ON h.vo_id = v.vo_id WHERE v.kind = $1",
    )
    .bind(kind)
    .fetch_one(&db.pool())
    .await
    .expect("the stored versions")
}

/// An EHR in a store that holds two templates of one root archetype, whose
/// category is `category`.
async fn templates(category: &str) -> (testkit::TestDb, Router, String) {
    let (db, app) = common::test_router().await;
    for (template, uid) in [
        (FIRST, "3f6c1d52-8a4e-4c1b-9d7f-51b0e2a6c701"),
        (SECOND, "b1a7e9c4-2d3f-4e58-8c60-7f4d9e1b2a02"),
    ] {
        let opt = item_narrowing_opt(template, uid, "ELEMENT").replace(
            "<code_list>433</code_list>",
            &format!("<code_list>{category}</code_list>"),
        );
        let request = req("POST", format!("{BASE}/definition/template/adl1.4"))
            .header("content-type", "application/xml")
            .body(opt)
            .build();
        let (status, _, said) = send(&app, request).await;
        assert_eq!(status, StatusCode::CREATED, "{template}: {said}");
    }
    let ehr = create_ehr(&app).await;
    (db, app, ehr)
}

#[tokio::test]
async fn one_directory_root_is_created_once() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let (root, episodes) = (folder("directory", "root"), folder("episodes", "root"));

    let (status, said) = commit(&app, &ehr, &[creation(&root), creation(&root)]).await;
    assert_eq!(status, StatusCode::CONFLICT, "twice in one set: {said}");
    assert_eq!(stored(&db, "FOLDER").await, (0, 0), "nothing is stored");

    let named = folder("directory", "other");
    let set = [creation(&root), creation(&episodes), creation(&named)];
    let (status, said) = commit(&app, &ehr, &set).await;
    assert_eq!(status, StatusCode::CREATED, "different roots: {said}");
    assert_eq!(stored(&db, "FOLDER").await, (3, 3));

    let (status, said) = commit(&app, &ehr, &[creation(&episodes)]).await;
    assert_eq!(status, StatusCode::CONFLICT, "one it already holds: {said}");
    let (status, _, said) = post(&app, &ehr, "directory", &root).await;
    assert_eq!(status, StatusCode::CONFLICT, "POST /directory: {said}");
    assert_eq!(stored(&db, "FOLDER").await, (3, 3), "nothing is stored");
}

#[tokio::test]
async fn a_persistent_composition_of_one_template_is_created_once() {
    let (db, app, ehr) = templates("431").await;
    let list = persistent(FIRST);

    let (status, said) = commit(&app, &ehr, &[creation(&list), creation(&list)]).await;
    assert_eq!(status, StatusCode::CONFLICT, "twice in one set: {said}");
    assert_eq!(
        stored(&db, "COMPOSITION").await,
        (0, 0),
        "nothing is stored"
    );

    let set = [creation(&list), creation(&persistent(SECOND))];
    let (status, said) = commit(&app, &ehr, &set).await;
    assert_eq!(status, StatusCode::CREATED, "two templates: {said}");

    let (status, said) = commit(&app, &ehr, &[creation(&list)]).await;
    assert_eq!(status, StatusCode::CONFLICT, "CONTRIBUTION: {said}");
    let (status, _, said) = post(&app, &ehr, "composition", &list).await;
    assert_eq!(status, StatusCode::CONFLICT, "POST: {said}");
    assert_eq!(stored(&db, "COMPOSITION").await, (2, 2));
}

/// The rule counts what is live once the whole set is written.
#[tokio::test]
async fn a_set_that_deletes_the_first_makes_room_for_a_second() {
    let (db, app, ehr) = templates("431").await;
    let list = persistent(FIRST);
    let (status, first, said) = post(&app, &ehr, "composition", &list).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let (status, said) = commit(&app, &ehr, &[creation(&list), deletion(&first)]).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 3));
}

#[tokio::test]
async fn an_event_composition_of_one_template_is_created_any_number_of_times() {
    let (db, app, ehr) = templates("433").await;
    let event = composition(FIRST, ("433", "event"));
    let (status, said) = commit(&app, &ehr, &[creation(&event), creation(&event)]).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_eq!(stored(&db, "COMPOSITION").await, (2, 2));
}

/// One member takes the one guarded statement, and a FOLDER beside it the
/// path that writes member by member: both keep the template.
#[tokio::test]
async fn an_update_keeps_the_template_on_every_way_in() {
    let (db, app, ehr) = templates("433").await;
    let event = ("433", "event");
    let (status, first, said) = post(&app, &ehr, "composition", &composition(FIRST, event)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let other = composition(SECOND, event);

    let object = first.split("::").next().expect("an object id");
    let request = req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
        .header("if-match", format!("\"{first}\""))
        .json(other.to_string())
        .build();
    let (status, _, said) = send(&app, request).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "PUT: {said}");

    let changed = modification(&first, &other);
    let beside = creation(&folder("directory", "root"));
    for set in [vec![changed.clone()], vec![changed, beside]] {
        let (status, said) = commit(&app, &ehr, &set).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
    }
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 1));
    assert_eq!(stored(&db, "FOLDER").await, (0, 0));

    let same = modification(&first, &composition(FIRST, event));
    let (status, said) = commit(&app, &ehr, &[same]).await;
    assert_eq!(status, StatusCode::CREATED, "the same template: {said}");
}

/// Runs `writes` at once, all of them waiting on the EHR row until the last
/// one queues: one is stored and every other answers `409`.
async fn one_wins(db: &testkit::TestDb, app: &Router, ehr: &str, writes: Vec<(&str, Value)>) {
    let mut held = db.pool().begin().await.expect("begin the hold");
    sqlx::query("SELECT 1 FROM clinical.ehr WHERE id = $1::uuid FOR UPDATE")
        .bind(ehr)
        .execute(&mut *held)
        .await
        .expect("hold the EHR row");
    let count = writes.len();
    let tasks: Vec<_> = writes
        .into_iter()
        .map(|(path, body)| {
            let (app, ehr, path) = (app.clone(), ehr.to_owned(), path.to_owned());
            tokio::spawn(async move { post(&app, &ehr, &path, &body).await })
        })
        .collect();
    testkit::lock_waits::queued(&db.pool(), count)
        .await
        .expect("every write waits on the hold");
    held.commit().await.expect("release the hold");
    let mut created = 0;
    for task in tasks {
        let (status, _, said) = task.await.expect("the write completes");
        if status == StatusCode::CREATED {
            created += 1;
        } else {
            assert_eq!(status, StatusCode::CONFLICT, "{said}");
        }
    }
    assert_eq!(created, 1, "exactly one is stored");
}

fn set_of(data: &Value) -> Value {
    json!({ "_type": "CONTRIBUTION", "versions": [creation(data)],
        "audit": audit("249", "creation") })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_writes_that_create_one_directory_root_at_once_one_is_stored() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let root = folder("directory", "root");
    let writes = vec![
        ("contribution", set_of(&root)),
        ("contribution", set_of(&root)),
        ("directory", root),
    ];
    one_wins(&db, &app, &ehr, writes).await;
    assert_eq!(stored(&db, "FOLDER").await, (1, 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_writes_that_create_one_persistent_composition_at_once_one_is_stored() {
    let (db, app, ehr) = templates("431").await;
    let list = persistent(FIRST);
    let writes = vec![
        ("contribution", set_of(&list)),
        ("composition", list.clone()),
        ("composition", list),
    ];
    one_wins(&db, &app, &ehr, writes).await;
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 1));
}
