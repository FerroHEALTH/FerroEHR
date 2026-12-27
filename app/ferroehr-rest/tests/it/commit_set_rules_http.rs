// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an EHR holds one of, and what an update keeps, on every way in.
//!
//! A FOLDER hierarchy of one root is created once (CNF
//! `master08-func_tc_ehr_contribution` §`commit_contribution` E.2). A
//! persistent COMPOSITION of one template is created once (CNF master07
//! `create_composition-same_opt_twice`, master08 `two_commits_second_creation`;
//! CNF itself calls that rule under debate in the SEC). An update keeps the
//! template of the version it follows (CNF master07
//! `update_composition-wrong_template`). ITS-REST overview §openehr-version has `POST` and `PUT` run as the
//! CONTRIBUTION does, so one rule holds for all three.

#![expect(
    clippy::disallowed_methods,
    reason = "a test holds a row on a raw pool connection, outside any request"
)]

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode};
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

/// The version of `data` that brings back the deleted `preceding`.
fn restoration(preceding: &str, data: &Value) -> Value {
    after(
        preceding,
        ("816", "restoration"),
        ("532", "complete"),
        Some(data),
    )
}

/// The `666|attestation|` member of the version `of`.
fn attested(of: &str) -> Value {
    let mut member = after(of, ("666", "attestation"), ("532", "complete"), None);
    let mut attestation = audit("666", "attestation");
    attestation["_type"] = json!("UPDATE_ATTESTATION");
    attestation["reason"] = json!({ "_type": "DV_TEXT", "value": "reviewed" });
    attestation["is_pending"] = json!(false);
    member["attestations"] = json!([attestation]);
    member
}

/// The uid of the trunk version after `uid`.
fn next(uid: &str) -> String {
    let (object, tree) = uid.rsplit_once("::").expect("a version uid");
    let trunk: u32 = tree.parse().expect("a trunk version");
    format!("{object}::{}", trunk + 1)
}

/// Posts `body` to `path` of the EHR: the status, the version it names and
/// what it says.
async fn post(app: &Router, ehr: &str, path: &str, body: &Value) -> (StatusCode, String, String) {
    let (status, headers, said) = send(app, posted(ehr, path, body)).await;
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

/// A refusal of a set names the member by its place in the request, on the one
/// statement and member by member, an attestation before it counted.
#[tokio::test]
async fn a_refused_member_is_named_by_its_place() {
    let (_db, app, ehr) = templates("433").await;
    let event = ("433", "event");
    let (status, first, said) = post(&app, &ehr, "composition", &composition(FIRST, event)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let changed = modification(&first, &composition(SECOND, event));
    let new = creation(&composition(FIRST, event));
    for set in [[new, changed.clone()], [attested(&first), changed]] {
        let (status, said) = commit(&app, &ehr, &set).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
        assert!(said.contains("versions[1]"), "{said}");
    }

    // A live version cannot become an abandoned one (RM common master06 §Version Lifecycle).
    let same = composition(FIRST, event);
    let illegal = after(
        &first,
        ("251", "modification"),
        ("801", "abandoned"),
        Some(&same),
    );
    let beside = creation(&folder("directory", "root"));
    for other in [creation(&same), beside] {
        let (status, said) = commit(&app, &ehr, &[other, illegal.clone()]).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
        assert!(said.contains("versions[1]"), "{said}");
    }

    let root = folder("directory", "root");
    let set = [
        creation(&folder("episodes", "root")),
        creation(&root),
        creation(&root),
    ];
    let (status, said) = commit(&app, &ehr, &set).await;
    assert_eq!(status, StatusCode::CONFLICT, "{said}");
    assert!(said.contains("versions[2]"), "{said}");
}

/// The owner and the version named are judged before the template (ITS-REST
/// `contribution_create`, `400` for a target that does not exist; the `412`
/// is that of `If-Match`), so a refusal shows nothing of another EHR's object.
#[tokio::test]
async fn a_target_is_judged_before_its_template() {
    let (db, app, ehr) = templates("433").await;
    let event = ("433", "event");
    let first = composition(FIRST, event);
    let (status, v1, said) = post(&app, &ehr, "composition", &first).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let other = create_ehr(&app).await;
    let changed = modification(&v1, &composition(SECOND, event));
    let beside = creation(&folder("directory", "root"));
    let sets = [vec![changed.clone()], vec![changed, beside]];

    for set in &sets {
        let (status, said) = commit(&app, &other, set).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "another EHR's: {said}");
        assert!(!said.contains(FIRST), "{said}");
    }

    for member in [deletion(&v1), attested(&v1)] {
        let (status, said) = commit(&app, &other, std::slice::from_ref(&member)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "another EHR's: {said}");
        assert!(!said.contains(FIRST), "{said}");
    }
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 1));

    let (status, said) = commit(&app, &ehr, &[modification(&v1, &first)]).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    for set in &sets {
        let (status, said) = commit(&app, &ehr, set).await;
        assert_eq!(status, StatusCode::PRECONDITION_FAILED, "{said}");
    }
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 2));
    assert_eq!(stored(&db, "FOLDER").await, (0, 0));
}

/// What a deleted object comes back as is judged as a creation is: our own
/// design, the `revert` edge being RM common master06 §Version Lifecycle.
#[tokio::test]
async fn a_deleted_persistent_composition_comes_back_only_when_no_other_lives() {
    let (db, app, ehr) = templates("431").await;
    let list = persistent(FIRST);
    let (status, first, said) = post(&app, &ehr, "composition", &list).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let (status, said) = commit(&app, &ehr, &[deletion(&first)]).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let (status, second, said) = post(&app, &ehr, "composition", &list).await;
    assert_eq!(status, StatusCode::CREATED, "after the delete: {said}");

    let back = restoration(&next(&first), &list);
    for set in [
        vec![back.clone()],
        vec![modification(&second, &list), back.clone()],
    ] {
        let (status, said) = commit(&app, &ehr, &set).await;
        assert_eq!(status, StatusCode::CONFLICT, "while another lives: {said}");
        assert!(
            said.contains(&format!("versions[{}]", set.len() - 1)),
            "{said}"
        );
    }
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 3));

    let (status, said) = commit(&app, &ehr, &[back, deletion(&second)]).await;
    assert_eq!(status, StatusCode::CREATED, "in place of the other: {said}");
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 5));
}

#[tokio::test]
async fn a_deleted_directory_root_comes_back_only_when_no_other_has_it() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let root = folder("directory", "root");
    let (status, first, said) = post(&app, &ehr, "directory", &root).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let (status, said) = commit(&app, &ehr, &[deletion(&first), creation(&root)]).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "deleted and created again: {said}"
    );
    assert_eq!(stored(&db, "FOLDER").await, (1, 3));

    let deleted = next(&first);
    let (status, said) = commit(&app, &ehr, &[restoration(&deleted, &root)]).await;
    assert_eq!(status, StatusCode::CONFLICT, "while another has it: {said}");
    let renamed = folder("directory", "older");
    let (status, said) = commit(&app, &ehr, &[restoration(&deleted, &renamed)]).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "under a root of its own: {said}"
    );
    assert_eq!(stored(&db, "FOLDER").await, (2, 4));
}

/// A live directory may take the name of another live root: an EHR that was
/// imported with two of one root updates each. No specification governs this:
/// our own design.
#[tokio::test]
async fn a_live_directory_may_be_renamed_to_another_root() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let (root, older) = (folder("directory", "root"), folder("directory", "older"));
    let (status, first, said) = post(&app, &ehr, "directory", &root).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let (status, said) = commit(&app, &ehr, &[creation(&older)]).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let (status, said) = commit(&app, &ehr, &[modification(&first, &older)]).await;
    assert_eq!(status, StatusCode::CREATED, "renamed: {said}");
    assert_eq!(stored(&db, "FOLDER").await, (2, 3));
}

/// Every state but the deleted one is live (RM common master06 §Version
/// Lifecycle), so a draft, a deactivated and an abandoned one each stand in
/// the way of a second.
#[tokio::test]
async fn a_first_in_any_state_but_deleted_refuses_a_second() {
    let (_db, app, _) = templates("431").await;
    let list = persistent(FIRST);
    let (draft, inactive) = (("553", "incomplete"), ("800", "inactive"));
    for states in [
        vec![draft],
        vec![inactive],
        vec![draft, ("801", "abandoned")],
    ] {
        let ehr = create_ehr(&app).await;
        let (status, mut tip, said) = post(&app, &ehr, "composition", &list).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        for state in &states {
            let member = after(&tip, ("251", "modification"), *state, Some(&list));
            let (status, said) = commit(&app, &ehr, &[member]).await;
            assert_eq!(status, StatusCode::CREATED, "{state:?}: {said}");
            tip = next(&tip);
        }
        let (status, _, said) = post(&app, &ehr, "composition", &list).await;
        assert_eq!(status, StatusCode::CONFLICT, "POST, {states:?}: {said}");
        let (status, said) = commit(&app, &ehr, &[creation(&list)]).await;
        assert_eq!(
            status,
            StatusCode::CONFLICT,
            "CONTRIBUTION, {states:?}: {said}"
        );
    }
}

/// An EHR can hold two of a kind from an import. A set is judged on what it
/// brings to life alone, so it attests and updates either of them.
#[tokio::test]
async fn a_set_is_not_refused_for_an_object_it_only_attests_or_updates() {
    let (db, app, ehr) = templates("431").await;
    let (status, first, said) = post(&app, &ehr, "composition", &persistent(FIRST)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let (status, _, said) = post(&app, &ehr, "composition", &persistent(SECOND)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    sqlx::query("UPDATE clinical.vo_head SET template_id = $1 WHERE kind = 'COMPOSITION'")
        .bind(FIRST)
        .execute(&db.pool())
        .await
        .expect("two of one template");

    let set = [creation(&folder("directory", "root")), attested(&first)];
    let (status, said) = commit(&app, &ehr, &set).await;
    assert_eq!(status, StatusCode::CREATED, "attested: {said}");
    let set = [
        creation(&folder("episodes", "root")),
        modification(&first, &persistent(FIRST)),
    ];
    let (status, said) = commit(&app, &ehr, &set).await;
    assert_eq!(status, StatusCode::CREATED, "updated: {said}");
}

/// A set that makes its EHR modifiable again writes the EHR row after it took
/// the lock of the rule, and creates what the EHR holds one of.
#[tokio::test]
async fn a_set_that_reactivates_its_ehr_creates_what_it_holds_one_of() {
    let (db, app, ehr) = templates("431").await;
    let path = format!("{BASE}/ehr/{ehr}/ehr_status");
    let (status, headers, said) = send(&app, req("GET", path.as_str()).build()).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    let mut state: Value = serde_json::from_str(&said).expect("the EHR_STATUS");
    state.as_object_mut().expect("an object").remove("uid");
    state["is_modifiable"] = json!(false);
    let request = req("PUT", path.as_str())
        .if_match(format!("\"{}\"", etag_uid(&headers)))
        .json(state.to_string())
        .build();
    let (status, headers, said) = send(&app, request).await;
    assert!(status.is_success(), "{status}: {said}");
    let inactive = etag_uid(&headers);

    let list = persistent(FIRST);
    let (status, said) = commit(&app, &ehr, &[creation(&list)]).await;
    assert_eq!(status, StatusCode::CONFLICT, "not modifiable: {said}");
    state["is_modifiable"] = json!(true);
    let set = [
        creation(&list),
        creation(&folder("directory", "root")),
        modification(&inactive, &state),
    ];
    let (status, said) = commit(&app, &ehr, &set).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 1));
    assert_eq!(stored(&db, "FOLDER").await, (1, 1));
}

/// A `POST` of `body` to `path` of the EHR.
fn posted(ehr: &str, path: &str, body: &Value) -> Request<Body> {
    req("POST", format!("{BASE}/ehr/{ehr}/{path}"))
        .json(body.to_string())
        .build()
}

/// Runs `writes` at once, all of them waiting on the EHR row until the last
/// one queues: what each answers, in their order.
async fn at_once(
    db: &testkit::TestDb,
    app: &Router,
    ehr: &str,
    writes: Vec<Request<Body>>,
) -> Vec<(StatusCode, String)> {
    let mut held = db.pool().begin().await.expect("begin the hold");
    sqlx::query("SELECT 1 FROM clinical.ehr WHERE id = $1::uuid FOR UPDATE")
        .bind(ehr)
        .execute(&mut *held)
        .await
        .expect("hold the EHR row");
    let count = writes.len();
    let tasks: Vec<_> = writes
        .into_iter()
        .map(|request| {
            let app = app.clone();
            tokio::spawn(async move { send(&app, request).await })
        })
        .collect();
    testkit::lock_waits::queued(&db.pool(), count)
        .await
        .expect("every write waits on the hold");
    held.commit().await.expect("release the hold");
    let mut answers = Vec::with_capacity(count);
    for task in tasks {
        let (status, _, said) = task.await.expect("the write completes");
        answers.push((status, said));
    }
    answers
}

/// Runs `writes` at once ([`at_once`]): one is stored and every other answers
/// `409`, or for a `PUT` that finds another directory in place, `412`.
async fn one_wins(db: &testkit::TestDb, app: &Router, ehr: &str, writes: Vec<Request<Body>>) {
    let puts: Vec<bool> = writes.iter().map(|w| w.method() == "PUT").collect();
    let answers = at_once(db, app, ehr, writes).await;
    let mut stored = 0;
    for ((status, said), put) in answers.into_iter().zip(puts) {
        if status.is_success() {
            stored += 1;
        } else {
            let refused = status == StatusCode::CONFLICT
                || (put && status == StatusCode::PRECONDITION_FAILED);
            assert!(refused, "{status}: {said}");
        }
    }
    assert_eq!(stored, 1, "exactly one is stored");
}

fn set_of(member: &Value) -> Value {
    json!({ "_type": "CONTRIBUTION", "versions": [member],
        "audit": audit("249", "creation") })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_writes_that_create_one_directory_root_at_once_one_is_stored() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let root = folder("directory", "root");
    let set = set_of(&creation(&root));
    let writes = vec![
        posted(&ehr, "contribution", &set),
        posted(&ehr, "contribution", &set),
        posted(&ehr, "directory", &root),
    ];
    one_wins(&db, &app, &ehr, writes).await;
    assert_eq!(stored(&db, "FOLDER").await, (1, 1));
}

/// The deleted directory is brought back by `PUT /directory` and by a
/// CONTRIBUTION, each beside a write that creates its root.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_a_directory_brought_back_and_its_root_created_at_once_one_is_stored() {
    let (db, app) = common::test_router().await;
    let root = folder("directory", "root");
    for by_put in [true, false] {
        let ehr = create_ehr(&app).await;
        let (status, first, said) = post(&app, &ehr, "directory", &root).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        let (status, said) = commit(&app, &ehr, &[deletion(&first)]).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        let deleted = next(&first);
        let (live, versions) = stored(&db, "FOLDER").await;
        let writes = if by_put {
            let back = req("PUT", format!("{BASE}/ehr/{ehr}/directory"))
                .if_match(format!("\"{deleted}\""))
                .json(root.to_string())
                .build();
            vec![
                back,
                posted(&ehr, "contribution", &set_of(&creation(&root))),
            ]
        } else {
            let back = set_of(&restoration(&deleted, &root));
            vec![
                posted(&ehr, "contribution", &back),
                posted(&ehr, "directory", &root),
            ]
        };
        one_wins(&db, &app, &ehr, writes).await;
        assert_eq!(stored(&db, "FOLDER").await, (live + 1, versions + 1));
    }
}

/// A CONTRIBUTION that adds a hierarchy of another root is stored whatever
/// `POST /directory` does beside it: neither takes the other's rank in
/// `EHR.folders`. The `POST` finds the slot free, or the other directory in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hierarchy_of_another_root_is_stored_beside_a_new_directory() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let set = set_of(&creation(&folder("episodes", "root")));
    let writes = vec![
        posted(&ehr, "contribution", &set),
        posted(&ehr, "directory", &folder("directory", "root")),
    ];
    let answers = at_once(&db, &app, &ehr, writes).await;
    let [(added, said), (created, refused)] = answers.as_slice() else {
        panic!("two answers: {answers:?}");
    };
    assert_eq!(*added, StatusCode::CREATED, "{said}");
    let hierarchies = if *created == StatusCode::CREATED {
        2
    } else {
        assert_eq!(*created, StatusCode::CONFLICT, "{refused}");
        assert!(refused.contains("already has a directory"), "{refused}");
        1
    };
    assert_eq!(stored(&db, "FOLDER").await, (hierarchies, hierarchies));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_writes_that_create_one_persistent_composition_at_once_one_is_stored() {
    let (db, app, ehr) = templates("431").await;
    let list = persistent(FIRST);
    let writes = vec![
        posted(&ehr, "contribution", &set_of(&creation(&list))),
        posted(&ehr, "composition", &list),
        posted(&ehr, "composition", &list),
    ];
    one_wins(&db, &app, &ehr, writes).await;
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 1));
}

/// How many CONTRIBUTIONs and item tags the store holds.
async fn contributions_and_tags(db: &testkit::TestDb) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM clinical.contribution), \
                (SELECT count(*) FROM clinical.item_tag)",
    )
    .fetch_one(&db.pool())
    .await
    .expect("the counts")
}

/// A creation refused inside its transaction leaves neither its CONTRIBUTION
/// nor the item tags its request brought.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_creation_refused_in_its_transaction_leaves_nothing() {
    let (db, app, ehr) = templates("431").await;
    let list = persistent(FIRST);
    let (contributions, tags) = contributions_and_tags(&db).await;
    let tagged = || {
        req("POST", format!("{BASE}/ehr/{ehr}/composition"))
            .header("openehr-item-tag", "key=\"reviewed\"")
            .json(list.to_string())
            .build()
    };
    one_wins(&db, &app, &ehr, vec![tagged(), tagged()]).await;
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 1));
    assert_eq!(
        contributions_and_tags(&db).await,
        (contributions + 1, tags + 1),
        "one CONTRIBUTION and one tag"
    );
}
