// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a commit does not refuse, on every way in, and what stays right after.
//!
//! An update may name another template than the version it follows: RM ehr
//! `versioned_composition.adoc` fixes `archetype_node_id` and `is_persistent`
//! across the versions of a COMPOSITION and nothing else. An EHR may hold more
//! than one persistent COMPOSITION of a template, and FOLDER hierarchies of
//! one root and name side by side (RM ehr master04 §Persistent Compositions,
//! §Folders). ITS-REST overview §openehr-version has `POST` and `PUT` run as
//! the CONTRIBUTION does, so the three accept alike.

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
use crate::smart_http::{config, issuer, token};
use ferroehr::db::domain::DomainPools;
use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;

pub(crate) const FIRST: &str = "cnf.tpl.problem_list";
pub(crate) const SECOND: &str = "cnf.tpl.medication_list";

pub(crate) fn coded(code: &str, value: &str) -> Value {
    json!({ "_type": "DV_CODED_TEXT", "value": value,
        "defining_code": { "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
            "code_string": code } })
}

/// A FOLDER root of the archetype `concept` named `name`.
pub(crate) fn folder(concept: &str, name: &str) -> Value {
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

/// An event COMPOSITION of `template`.
pub(crate) fn event(template: &str) -> Value {
    composition(template, ("433", "event"))
}

/// An event COMPOSITION that names no template.
pub(crate) fn untemplated() -> Value {
    let mut composition = event(FIRST);
    composition["archetype_details"]
        .as_object_mut()
        .expect("an object")
        .remove("template_id");
    composition
}

/// An update no version of an event COMPOSITION may be: a persistent one (RM
/// ehr `versioned_composition.adoc`, `Persistent_validity`).
fn of_another_persistence() -> Value {
    let mut composition = untemplated();
    composition["category"] = coded("431", "persistent");
    composition
}

fn persistent(template: &str) -> Value {
    composition(template, ("431", "persistent"))
}

pub(crate) fn audit(code: &str, value: &str) -> Value {
    json!({ "change_type": coded(code, value),
        "committer": { "_type": "PARTY_IDENTIFIED", "name": "Tester" } })
}

pub(crate) fn creation(data: &Value) -> Value {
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

pub(crate) fn modification(preceding: &str, data: &Value) -> Value {
    after(
        preceding,
        ("251", "modification"),
        ("532", "complete"),
        Some(data),
    )
}

pub(crate) fn deletion(preceding: &str) -> Value {
    after(preceding, ("523", "deleted"), ("523", "deleted"), None)
}

/// The version of `data` that brings back the deleted `preceding`.
pub(crate) fn restoration(preceding: &str, data: &Value) -> Value {
    after(
        preceding,
        ("816", "restoration"),
        ("532", "complete"),
        Some(data),
    )
}

/// The `666|attestation|` member of the version `of`.
pub(crate) fn attested(of: &str) -> Value {
    let mut member = after(of, ("666", "attestation"), ("532", "complete"), None);
    let mut attestation = audit("666", "attestation");
    attestation["_type"] = json!("UPDATE_ATTESTATION");
    attestation["reason"] = json!({ "_type": "DV_TEXT", "value": "reviewed" });
    attestation["is_pending"] = json!(false);
    member["attestations"] = json!([attestation]);
    member
}

/// The uid of the trunk version after `uid`.
pub(crate) fn next(uid: &str) -> String {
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

/// Two templates of one root archetype, whose category is `category`.
pub(crate) fn opts(category: &str) -> [(&'static str, String); 2] {
    [
        (FIRST, "3f6c1d52-8a4e-4c1b-9d7f-51b0e2a6c701"),
        (SECOND, "b1a7e9c4-2d3f-4e58-8c60-7f4d9e1b2a02"),
    ]
    .map(|(template, uid)| {
        let opt = item_narrowing_opt(template, uid, "ELEMENT").replace(
            "<code_list>433</code_list>",
            &format!("<code_list>{category}</code_list>"),
        );
        (template, opt)
    })
}

/// An EHR in a store that holds two templates of one root archetype, whose
/// category is `category`.
async fn templates(category: &str) -> (testkit::TestDb, Router, String) {
    let (db, app) = common::test_router().await;
    for (template, opt) in opts(category) {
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

/// RM ehr master04 §Folders: "at any time, an entirely new Folder hierarchy may
/// be added, which will be referenced by a new member of the `EHR.folders`
/// attribute". The directory stays the first of them, and its paths are read
/// in it alone (ITS-REST `parameters/query/path.yaml`: "FOLDERs in the
/// directory").
#[tokio::test]
async fn hierarchies_of_one_root_and_name_stand_side_by_side() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let with = |sub: &str| {
        let mut root = folder("directory", "root");
        root["folders"] = json!([folder("directory", sub)]);
        root
    };
    let set = [creation(&with("a")), creation(&with("b"))];
    let (status, said) = commit(&app, &ehr, &set).await;
    assert_eq!(status, StatusCode::CREATED, "two in one set: {said}");
    let (status, said) = commit(&app, &ehr, &[creation(&with("c"))]).await;
    assert_eq!(status, StatusCode::CREATED, "one more: {said}");
    assert_eq!(stored(&db, "FOLDER").await, (3, 3));

    let (status, _, said) = post(&app, &ehr, "directory", &with("d")).await;
    assert_eq!(status, StatusCode::CONFLICT, "POST /directory: {said}");
    assert_eq!(stored(&db, "FOLDER").await, (3, 3), "nothing is stored");

    for (path, expected) in [
        ("a", StatusCode::OK),
        ("b", StatusCode::NOT_FOUND),
        ("c", StatusCode::NOT_FOUND),
    ] {
        let uri = format!("{BASE}/ehr/{ehr}/directory?path={path}");
        let (status, _, said) = send(&app, req("GET", uri).build()).await;
        assert_eq!(status, expected, "{path}: {said}");
    }
    let names = "SELECT f/name/value FROM EHR e CONTAINS FOLDER f";
    let expected = ["a", "b", "c", "root", "root", "root"];
    assert_eq!(cells(&app, names).await, expected);
    let below = "SELECT s/name/value FROM EHR e CONTAINS FOLDER f CONTAINS FOLDER s";
    assert_eq!(cells(&app, below).await, ["a", "b", "c"]);
}

/// RM ehr master04 §Persistent Compositions: "the possibility of more than one
/// instance of some, e.g. multiple condition-specific problem lists".
#[tokio::test]
async fn an_ehr_holds_more_than_one_persistent_composition_of_one_template() {
    let (db, app, ehr) = templates("431").await;
    let list = persistent(FIRST);
    let (status, first, said) = post(&app, &ehr, "composition", &list).await;
    assert_eq!(status, StatusCode::CREATED, "the first: {said}");
    let (status, _, said) = post(&app, &ehr, "composition", &list).await;
    assert_eq!(status, StatusCode::CREATED, "a second by POST: {said}");
    let set = [creation(&list), creation(&list)];
    let (status, said) = commit(&app, &ehr, &set).await;
    assert_eq!(status, StatusCode::CREATED, "two in one set: {said}");
    assert_eq!(stored(&db, "COMPOSITION").await, (4, 4));

    let (status, said) = commit(&app, &ehr, &[deletion(&first)]).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    assert_eq!(stored(&db, "COMPOSITION").await, (3, 5));
    let back = restoration(&next(&first), &list);
    let (status, said) = commit(&app, &ehr, &[back]).await;
    assert_eq!(status, StatusCode::CREATED, "brought back: {said}");
    assert_eq!(stored(&db, "COMPOSITION").await, (4, 6));
}

/// Updates the COMPOSITION version `preceding` to `data` in each way in: a
/// `PUT`, a set the one guarded statement writes, and a set written member by
/// member for the FOLDER beside it.
async fn update(
    app: &Router,
    ehr: &str,
    way: usize,
    (preceding, data): (&str, &Value),
) -> (StatusCode, String) {
    let changed = modification(preceding, data);
    match way {
        0 => {
            let object = preceding.split("::").next().expect("an object id");
            let request = req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
                .if_match(format!("\"{preceding}\""))
                .json(data.to_string())
                .build();
            let (status, _, said) = send(app, request).await;
            (status, said)
        }
        1 => commit(app, ehr, &[changed]).await,
        _ => {
            let beside = creation(&folder("directory", "root"));
            commit(app, ehr, &[changed, beside]).await
        }
    }
}

/// ITS-REST `composition_update`: a `uid` in the body "must match the
/// `uid_based_id` in the URL"; the other ways in are held to it as well, in JSON and
/// in XML.
#[tokio::test]
async fn an_update_takes_only_the_uid_of_its_own_composition() {
    const OTHER: &str = "8849182c-82ad-4088-a07f-48ead4180515";
    let (db, app, ehr) = templates("433").await;
    let (status, first, said) = post(&app, &ehr, "composition", &event(FIRST)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let own = first.split("::").next().expect("an object id");
    let foreign = first.replace(own, OTHER);
    let named = |class: &str, uid: &str| {
        let mut data = event(FIRST);
        data["uid"] = json!({ "_type": class, "value": uid });
        data
    };
    for data in [
        named("HIER_OBJECT_ID", OTHER),
        named("OBJECT_VERSION_ID", &foreign),
    ] {
        for way in 0..3 {
            let (status, said) = update(&app, &ehr, way, (&first, &data)).await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "way {way}: {said}"
            );
        }
        let set = [modification(&first, &data), creation(&event(FIRST))];
        let (status, said) = commit(&app, &ehr, &set).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "beside one: {said}"
        );
    }

    let at = format!("{BASE}/ehr/{ehr}/composition/{own}");
    let read = req("GET", at.clone()).accept("application/xml").build();
    let (status, _, xml) = send(&app, read).await;
    assert_eq!(status, StatusCode::OK, "{xml}");
    assert!(xml.contains(&first), "{xml}");
    let put = |body: String| {
        req("PUT", at.clone())
            .if_match(format!("\"{first}\""))
            .header("content-type", "application/xml")
            .body(body)
            .build()
    };
    let (status, _, said) = send(&app, put(xml.replace(own, OTHER))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "XML: {said}");
    assert_eq!(
        stored(&db, "COMPOSITION").await,
        (1, 1),
        "nothing is stored"
    );
    let (status, _, said) = send(&app, put(xml.clone())).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "its own, in XML: {said}");

    let mut latest = next(&first);
    for way in 0..3 {
        let data = named("OBJECT_VERSION_ID", &latest);
        let (status, said) = update(&app, &ehr, way, (&latest, &data)).await;
        assert!(status.is_success(), "its own, way {way}: {status} {said}");
        latest = next(&latest);
    }
}

/// The first cells of the rows of `q`, sorted.
async fn cells(app: &Router, q: &str) -> Vec<String> {
    cells_of(app, q, None).await
}

/// [`cells`] as the bearer of `credential` reads them.
async fn cells_of(app: &Router, q: &str, credential: Option<&str>) -> Vec<String> {
    let mut request = req("POST", format!("{BASE}/query/aql"));
    if let Some(credential) = credential {
        request = request.auth(credential);
    }
    let request = request.json(json!({ "q": q }).to_string()).build();
    let (status, _, said) = send(app, request).await;
    assert_eq!(status, StatusCode::OK, "{q}: {said}");
    let answer: Value = serde_json::from_str(&said).expect("a RESULT_SET");
    let mut cells: Vec<String> = answer["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row[0].as_str().unwrap_or("null").to_owned())
        .collect();
    cells.sort_unstable();
    cells
}

const TEMPLATE_OF_LATEST: &str =
    "SELECT c/archetype_details/template_id/value FROM EHR e CONTAINS COMPOSITION c";
const TEMPLATE_OF_ALL: &str = "SELECT c/archetype_details/template_id/value \
     FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c";

/// Each version is read, queried and kept with the template it names.
#[tokio::test]
async fn an_update_may_name_another_template_on_every_way_in() {
    for way in 0..3 {
        let (db, app, ehr) = templates("433").await;
        let (status, first, said) = post(&app, &ehr, "composition", &event(FIRST)).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        let (status, said) = update(&app, &ehr, way, (&first, &event(SECOND))).await;
        assert!(status.is_success(), "way {way}: {status}: {said}");
        assert_eq!(stored(&db, "COMPOSITION").await, (1, 2));

        for (uid, template) in [(first.clone(), FIRST), (next(&first), SECOND)] {
            let path = format!("{BASE}/ehr/{ehr}/composition/{uid}");
            let (status, _, said) = send(&app, req("GET", path.as_str()).build()).await;
            assert_eq!(status, StatusCode::OK, "{said}");
            let read: Value = serde_json::from_str(&said).expect("a COMPOSITION");
            let named = &read["archetype_details"]["template_id"]["value"];
            assert_eq!(named, template, "way {way}");
            for form in ["flat", "structured"] {
                let request = req("GET", path.as_str())
                    .header("accept", format!("application/openehr.wt.{form}+json"))
                    .build();
                let (status, _, said) = send(&app, request).await;
                assert_eq!(status, StatusCode::OK, "{form} of {template}: {said}");
            }
        }

        assert_eq!(cells(&app, TEMPLATE_OF_LATEST).await, [SECOND]);
        assert_eq!(cells(&app, TEMPLATE_OF_ALL).await, [SECOND, FIRST]);
        for (template, latest) in [(FIRST, 0), (SECOND, 1)] {
            let only = format!("WHERE c/archetype_details/template_id/value = '{template}'");
            let found = cells(&app, &format!("{TEMPLATE_OF_LATEST} {only}")).await;
            assert_eq!(found.len(), latest, "the latest of {template}");
            let found = cells(&app, &format!("{TEMPLATE_OF_ALL} {only}")).await;
            assert_eq!(found, [template]);
        }

        let svc = FerroEhrService::new(&DomainPools::from_shared(&db.pool()));
        for template in [FIRST, SECOND] {
            let deleted = Box::pin(svc.admin_template_delete(template)).await;
            assert!(
                matches!(deleted, Err(ServiceError::Conflict(_))),
                "a version still uses {template}: {deleted:?}"
            );
        }
    }
}

/// The new version is judged by the template it names, which the store has to
/// hold (ITS-REST `responses/422.yaml`: "the underlying template is not known").
#[tokio::test]
async fn an_update_to_an_unknown_template_is_refused_on_every_way_in() {
    let (db, app, ehr) = templates("433").await;
    let (status, first, said) = post(&app, &ehr, "composition", &event(FIRST)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    for way in 0..3 {
        let unknown = event("cnf.tpl.not_uploaded");
        let (status, said) = update(&app, &ehr, way, (&first, &unknown)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{way}: {said}");
    }
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 1));
    assert_eq!(stored(&db, "FOLDER").await, (0, 0));
}

/// A template, none, and another one: each version stands on its own (#8515).
#[tokio::test]
async fn a_version_without_a_template_may_stand_between_two_that_name_one() {
    for way in 0..2 {
        let (db, app, ehr) = templates("433").await;
        let (status, first, said) = post(&app, &ehr, "composition", &event(FIRST)).await;
        assert_eq!(status, StatusCode::CREATED, "{said}");
        let (status, said) = update(&app, &ehr, way, (&first, &untemplated())).await;
        assert!(status.is_success(), "none: {status}: {said}");
        let second = next(&first);
        let (status, said) = update(&app, &ehr, way, (&second, &event(SECOND))).await;
        assert!(status.is_success(), "another: {status}: {said}");
        assert_eq!(stored(&db, "COMPOSITION").await, (1, 3));
        assert_eq!(cells(&app, TEMPLATE_OF_LATEST).await, [SECOND]);
        assert_eq!(cells(&app, TEMPLATE_OF_ALL).await, [SECOND, FIRST, "null"]);
    }
}

/// `composition-<templateId>` is "access to compositions of a given template"
/// (SMART on openEHR master08 §Resource Scopes): an update needs it for the
/// version it follows and the one it writes, and a read or a query of earlier
/// versions for the template each names.
#[tokio::test]
async fn a_scope_covers_the_template_of_each_version() {
    let issuer = issuer().await;
    let uri = issuer.uri();
    let (db, app) = common::app(config(&uri, false)).await;
    let svc = FerroEhrService::new(&DomainPools::from_shared(&db.pool()));
    for (_, opt) in opts("433") {
        svc.template_adl14_upload(&opt)
            .await
            .expect("the template uploads");
    }
    let bearer = |scope: &str| token(&uri, scope, &json!({}));
    let every = bearer("user/composition-*.cruds user/aql-*.s");
    let request = req("POST", format!("{BASE}/ehr")).auth(&every).build();
    let (status, headers, said) = send(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let ehr = etag_uid(&headers);
    let request = req("POST", format!("{BASE}/ehr/{ehr}/composition"))
        .auth(&every)
        .json(event(FIRST).to_string())
        .build();
    let (status, headers, said) = send(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let first = etag_uid(&headers);

    let object = first.split("::").next().expect("an object id");
    let put = |credential: &str| {
        req("PUT", format!("{BASE}/ehr/{ehr}/composition/{object}"))
            .auth(credential)
            .if_match(format!("\"{first}\""))
            .json(event(SECOND).to_string())
            .build()
    };
    let of = |template: &str| format!("user/composition-{template}.cruds");
    for one in [FIRST, SECOND] {
        let (status, _, said) = send(&app, put(&bearer(&of(one)))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{one} alone: {said}");
    }
    assert_eq!(stored(&db, "COMPOSITION").await, (1, 1));
    let both = bearer(&format!("{} {}", of(FIRST), of(SECOND)));
    let (status, _, said) = send(&app, put(&both)).await;
    assert!(status.is_success(), "both: {status}: {said}");

    let second = next(&first);
    for (template, covered, other, latest) in [
        (FIRST, &first, &second, Vec::new()),
        (SECOND, &second, &first, vec![SECOND]),
    ] {
        let reader = bearer(&format!("{} user/aql-*.s", of(template)));
        for (uid, expected) in [(covered, StatusCode::OK), (other, StatusCode::FORBIDDEN)] {
            let request = req("GET", format!("{BASE}/ehr/{ehr}/composition/{uid}"))
                .auth(&reader)
                .build();
            let (status, _, said) = send(&app, request).await;
            assert_eq!(status, expected, "{template}, {uid}: {said}");
        }
        let found = cells_of(&app, TEMPLATE_OF_LATEST, Some(&reader)).await;
        assert_eq!(found, latest, "the latest, read by {template}");
        let found = cells_of(&app, TEMPLATE_OF_ALL, Some(&reader)).await;
        assert_eq!(found, [template], "every version, read by {template}");
    }

    // A version two cells show is read once, and a bound caller gets only the versions
    // their own gate admits, whoever asked for the same page before (#8471).
    let page = async |credential: &str| {
        let q = "SELECT c, c FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c \
                 LIMIT 10";
        let request = req("POST", format!("{BASE}/query/aql"))
            .auth(credential)
            .json(json!({ "q": q }).to_string())
            .build();
        let (status, _, said) = send(&app, request).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        let answer: Value = serde_json::from_str(&said).expect("a RESULT_SET");
        let mut shown = Vec::new();
        for row in answer["rows"].as_array().expect("rows") {
            assert_eq!(row[0], row[1], "two cells of one version");
            let template = &row[0]["archetype_details"]["template_id"]["value"];
            shown.push(template.as_str().expect("a template").to_owned());
        }
        shown.sort_unstable();
        shown
    };
    for _ in 0..7 {
        assert_eq!(page(&every).await, [SECOND, FIRST], "the open caller");
    }
    for template in [FIRST, SECOND] {
        let reader = bearer(&format!("{} user/aql-*.s", of(template)));
        assert_eq!(page(&reader).await, [template], "read by {template}");
    }
    assert_eq!(page(&every).await, [SECOND, FIRST], "the open caller again");
}

/// A refusal of a set names the member by its place in the request, on the one
/// statement and member by member, an attestation before it counted.
#[tokio::test]
async fn a_refused_member_is_named_by_its_place() {
    let (_db, app, ehr) = templates("433").await;
    let (status, first, said) = post(&app, &ehr, "composition", &event(FIRST)).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let changed = modification(&first, &of_another_persistence());
    let new = creation(&event(FIRST));
    for set in [[new, changed.clone()], [attested(&first), changed]] {
        let (status, said) = commit(&app, &ehr, &set).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{said}");
        assert!(said.contains("versions[1]"), "{said}");
    }

    // A live version cannot become an abandoned one (RM common master06 §Version Lifecycle).
    let same = event(FIRST);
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
}

/// The owner and the version named are judged before the content (ITS-REST
/// `contribution_create`, `400` for a target that does not exist; the `412`
/// is that of `If-Match`), so a refusal shows nothing of another EHR's object.
#[tokio::test]
async fn a_target_is_judged_before_its_content() {
    let (db, app, ehr) = templates("433").await;
    let first = event(FIRST);
    let (status, v1, said) = post(&app, &ehr, "composition", &first).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let other = create_ehr(&app).await;
    let changed = modification(&v1, &of_another_persistence());
    let beside = creation(&folder("directory", "root"));
    let sets = [vec![changed.clone()], vec![changed, beside]];

    for set in &sets {
        let (status, said) = commit(&app, &other, set).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "another EHR's: {said}");
        assert!(!said.contains("persistent"), "{said}");
    }

    for member in [deletion(&v1), attested(&v1)] {
        let (status, said) = commit(&app, &other, std::slice::from_ref(&member)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "another EHR's: {said}");
        assert!(!said.contains("persistent"), "{said}");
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

/// A deleted hierarchy may come back beside one of its root and name.
#[tokio::test]
async fn a_deleted_hierarchy_comes_back_beside_another_of_its_root() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let root = folder("directory", "root");
    let (status, first, said) = post(&app, &ehr, "directory", &root).await;
    assert_eq!(status, StatusCode::CREATED, "{said}");
    let (status, said) = commit(&app, &ehr, &[deletion(&first), creation(&root)]).await;
    assert_eq!(status, StatusCode::CREATED, "deleted and created: {said}");
    assert_eq!(stored(&db, "FOLDER").await, (1, 3));
    let back = restoration(&next(&first), &root);
    let (status, said) = commit(&app, &ehr, &[back]).await;
    assert_eq!(status, StatusCode::CREATED, "brought back: {said}");
    assert_eq!(stored(&db, "FOLDER").await, (2, 4));
}

/// A set that makes its EHR modifiable again creates a directory beside a
/// composition.
#[tokio::test]
async fn a_set_that_reactivates_its_ehr_creates_a_directory() {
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

/// Every hierarchy a CONTRIBUTION adds is stored, whatever runs beside it:
/// none takes the rank of another in `EHR.folders`. Of the `POST /directory`
/// at most one is, and the others answer that the EHR has a directory.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hierarchies_added_at_once_are_all_stored_and_one_directory_is_created() {
    let (db, app) = common::test_router().await;
    let ehr = create_ehr(&app).await;
    let root = folder("directory", "root");
    let set = json!({ "_type": "CONTRIBUTION", "versions": [creation(&root)],
        "audit": audit("249", "creation") });
    let writes = vec![
        posted(&ehr, "contribution", &set),
        posted(&ehr, "contribution", &set),
        posted(&ehr, "directory", &root),
        posted(&ehr, "directory", &root),
    ];
    let answers = at_once(&db, &app, &ehr, writes).await;
    let (sets, directories) = answers.split_at(2);
    for (status, said) in sets {
        assert_eq!(*status, StatusCode::CREATED, "{said}");
    }
    let mut created = 0;
    for (status, said) in directories {
        if *status == StatusCode::CREATED {
            created += 1;
        } else {
            assert_eq!(*status, StatusCode::CONFLICT, "{said}");
            assert!(said.contains("already has a directory"), "{said}");
        }
    }
    assert!(created <= 1, "one directory: {directories:?}");
    assert_eq!(stored(&db, "FOLDER").await, (2 + created, 2 + created));
}
