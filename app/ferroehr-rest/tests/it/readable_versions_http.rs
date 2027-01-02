// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The container of an object, the EHR and an EHR Extract speak of the versions their
//! reader may read: `time_created` is the commit time of the first of them and
//! `total_version_count` their number, as the revision history lists them.
//! The directory dates the EHR from the first of them.
//! Regulation (EU) 2025/327 Art. 8 goes before RM common `versioned_object.adoc`
//! and the RM EHR Extract `x_versioned_object.adoc`, which speak of every version.
//! That order is our own design.

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use crate::access_directory_http::folder;
use crate::access_evaluator_http::{app, credential, ehr_with_composition, naming, send};
use crate::common::{self, BASE, EXT};
use crate::controller_rules_http::IPS;
use crate::import_rules_http::{import, new_object};
use crate::smart_extract_http::item;

/// The template the settings of the EHR keep from the nurse.
const KEPT: &str = "Another.v1";

/// The commit time of the version `number` of the object in [`ehr_of`].
fn committed(number: i32) -> jiff::Timestamp {
    format!("2026-02-0{number}T10:00:00Z")
        .parse()
        .expect("an instant")
}

/// An EHR with one COMPOSITION in the versions `templates`, each of the commit
/// time [`committed`] gives it, whose settings keep
/// the template [`KEPT`] from the nurse; the EHR and the object.
async fn ehr_of(
    (pool, svc, app): (&sqlx::PgPool, &ferroehr::service::FerroEhrService, &Router),
    templates: &[&str],
) -> (String, String) {
    let (ehr, _) = ehr_with_composition(app).await;
    let nurse = common::basic_person(pool, "nurse").await;
    let object = new_object(templates);
    let id = object["item"]["uid"]["value"]
        .as_str()
        .expect("the object's uid")
        .to_owned();
    let versions = object["item"]["versions"].as_array().expect("versions");
    for (number, version) in (1_i32..).zip(versions) {
        let one = item("X_VERSIONED_COMPOSITION", std::slice::from_ref(version));
        let (status, body) = import(app, &format!("/{ehr}"), "psychiatrist", &[one]).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "version {number}: {body}");
        let dated = sqlx::query(
            "UPDATE clinical.commit_audit_facts SET time_committed = $1::text::timestamptz \
             WHERE id = (SELECT commit_audit_id FROM clinical.version \
                         WHERE vo_id = $2::text::uuid AND sys_version = $3)",
        )
        .bind(committed(number).to_string())
        .bind(&id)
        .bind(number)
        .execute(pool)
        .await
        .expect("the version is dated");
        assert_eq!(
            dated.rows_affected(),
            1,
            "version {number} has its own audit"
        );
    }
    let mut directive = common::access_directive("restriction", &[]);
    directive["applies_to"] = naming(nurse);
    directive["data"] = json!([{ "_type": "ACCESS_DATA_SCOPE", "templates": [KEPT] }]);
    let settings = common::directive_settings(&[directive]);
    common::commit_access_settings(svc, ehr.parse().expect("an EHR id"), settings).await;
    (ehr, id)
}

/// The `X_VERSIONED_COMPOSITION` of `object` in the extract `body`.
fn of_object(body: &str, object: &str) -> Value {
    let extract: Value = serde_json::from_str(body).expect("an EXTRACT");
    extract["chapters"][0]["items"]
        .as_array()
        .expect("the items of the chapter")
        .iter()
        .map(|item| &item["item"])
        .find(|item| item["uid"]["value"] == object)
        .expect("the object is in the extract")
        .clone()
}

/// What an export by specification gives `user` of `object`, with the revision
/// history, and with every version when `all`.
async fn by_specification(
    app: &Router,
    (ehr, object): (&str, &str),
    user: &str,
    all: bool,
) -> Value {
    let spec = json!({ "_type": "EXTRACT_SPEC",
        "version_spec": { "_type": "EXTRACT_VERSION_SPEC", "include_all_versions": all,
            "include_revision_history": true, "include_data": true },
        "manifest": { "_type": "EXTRACT_MANIFEST", "entities": [{
            "_type": "EXTRACT_ENTITY_MANIFEST", "extract_id_key": ehr,
            "ehr_id": ehr, "other_ids": [] }] },
        "extract_type": { "_type": "DV_CODED_TEXT", "value": "openehr-ehr",
            "defining_code": { "_type": "CODE_PHRASE", "code_string": "openehr-ehr",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } },
        "include_multimedia": true, "priority": 0, "link_depth": 0 });
    let body = Some(("application/json", spec.to_string()));
    let uri = format!("{EXT}/message/export");
    let (status, body) = send(app, "POST", &uri, user, None, body).await;
    assert_eq!(status, StatusCode::OK, "{user}: {body}");
    of_object(&body, object)
}

/// How many entries the list at `pointer` of `item` has.
fn entries(item: &Value, pointer: &str) -> usize {
    item.pointer(pointer)
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

/// Asserts that `item` counts `held` versions, carries `given` of them and has a
/// revision of each it counts.
fn assert_counts(item: &Value, held: usize, given: usize) {
    assert_eq!(item["total_version_count"], json!(held), "the total");
    assert_eq!(item["extract_version_count"], json!(given), "the extract's");
    assert_eq!(entries(item, "/versions"), given, "the versions");
    assert_eq!(
        entries(item, "/revision_history/items"),
        held,
        "the revisions"
    );
}

/// An extract of every version counts those its requestor may read.
#[tokio::test]
async fn an_extract_of_every_version_counts_those_it_may_give() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, object) = ehr_of((&pool, &*svc, &app), &[IPS, KEPT, IPS]).await;
    let item = by_specification(&app, (&ehr, &object), "nurse", true).await;
    assert_counts(&item, 2, 2);
}

/// An extract of the latest version counts the versions its requestor may read.
#[tokio::test]
async fn an_extract_of_the_latest_version_counts_those_it_may_give() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, object) = ehr_of((&pool, &*svc, &app), &[KEPT, IPS]).await;
    let item = by_specification(&app, (&ehr, &object), "nurse", false).await;
    assert_counts(&item, 1, 1);
}

/// The export of a whole EHR counts the versions its requestor may read.
#[tokio::test]
async fn the_extract_of_a_whole_ehr_counts_those_it_may_give() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, object) = ehr_of((&pool, &*svc, &app), &[KEPT, IPS]).await;
    let uri = format!("{EXT}/message/export/{ehr}");
    for (user, held) in [("psychiatrist", 2), ("nurse", 1)] {
        let (status, body) = send(&app, "GET", &uri, user, None, None).await;
        assert_eq!(status, StatusCode::OK, "{user}: {body}");
        let item = of_object(&body, &object);
        assert_eq!(item["total_version_count"], json!(held), "{user}");
        assert_eq!(item["extract_version_count"], json!(1), "{user}");
    }
}

/// A requestor who may read every version is told of each, as the RM EHR Extract has it.
#[tokio::test]
async fn an_extract_counts_every_version_for_who_may_read_them_all() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, object) = ehr_of((&pool, &*svc, &app), &[IPS, KEPT, IPS]).await;
    let every = by_specification(&app, (&ehr, &object), "psychiatrist", true).await;
    assert_counts(&every, 3, 3);
    let latest = by_specification(&app, (&ehr, &object), "psychiatrist", false).await;
    assert_counts(&latest, 3, 1);
}

/// The instant `time_created` of `container` names.
fn created(container: &Value) -> jiff::Timestamp {
    container["time_created"]["value"]
        .as_str()
        .expect("a time_created")
        .parse()
        .expect("an instant")
}

/// The `VERSIONED_COMPOSITION` of `object` as its own route gives it to `user`.
async fn container(app: &Router, (ehr, object): (&str, &str), user: &str) -> Value {
    let uri = format!("{BASE}/ehr/{ehr}/versioned_composition/{object}");
    let (status, body) = send(app, "GET", &uri, user, None, None).await;
    assert_eq!(status, StatusCode::OK, "{user}: {body}");
    serde_json::from_str(&body).expect("a VERSIONED_COMPOSITION")
}

/// The container is as old as the first version its reader may read.
#[tokio::test]
async fn a_container_is_as_old_as_the_first_version_it_may_give() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, object) = ehr_of((&pool, &*svc, &app), &[KEPT, IPS, IPS]).await;
    let given = container(&app, (&ehr, &object), "nurse").await;
    assert_eq!(created(&given), committed(2));
}

/// The object in an extract is as old as the first version its requestor may read.
#[tokio::test]
async fn an_object_in_an_extract_is_as_old_as_the_first_version_it_may_give() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, object) = ehr_of((&pool, &*svc, &app), &[KEPT, IPS, IPS]).await;
    let given = by_specification(&app, (&ehr, &object), "nurse", true).await;
    assert_eq!(created(&given), committed(2));
}

/// For a reader who may read every version, and for one whose first version is
/// among those they may read, the object is as old as its first version.
#[tokio::test]
async fn an_object_is_as_old_as_its_first_version_for_who_may_read_it() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, object) = ehr_of((&pool, &*svc, &app), &[IPS, KEPT, IPS]).await;
    for user in ["psychiatrist", "nurse"] {
        let given = container(&app, (&ehr, &object), user).await;
        assert_eq!(created(&given), committed(1), "the route, {user}");
        let given = by_specification(&app, (&ehr, &object), user, true).await;
        assert_eq!(created(&given), committed(1), "the extract, {user}");
    }
}

/// The `Last-Modified` of the answer to `user`'s read of `uri`.
async fn last_modified(app: &Router, uri: &str, user: &str) -> String {
    let request = Request::get(uri)
        .header(header::AUTHORIZATION, credential(user))
        .header(header::ACCEPT, "application/json")
        .body(Body::empty())
        .expect("a request");
    let (status, headers, body) = common::send(app, request).await;
    assert_eq!(status, StatusCode::OK, "{user}: {body}");
    headers[header::LAST_MODIFIED]
        .to_str()
        .expect("a date")
        .to_owned()
}

/// `instant` as a `Last-Modified` names it (RFC 9110 §5.6.7).
fn http_date(instant: jiff::Timestamp) -> String {
    instant.strftime("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

/// The `Last-Modified` of a container is the commit time of its newest version.
#[tokio::test]
async fn a_container_is_dated_by_its_newest_version() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let (ehr, object) = ehr_of((&pool, &*svc, &app), &[KEPT, IPS, IPS]).await;
    let uri = format!("{BASE}/ehr/{ehr}/versioned_composition/{object}");
    for user in ["psychiatrist", "nurse"] {
        let dated = last_modified(&app, &uri, user).await;
        assert_eq!(dated, http_date(committed(3)), "{user}");
    }
}

/// An EHR older than its directory of two versions, each of the commit time
/// [`committed`] gives it, whose settings keep the folders recorded before the
/// second from the nurse.
async fn ehr_with_directory(
    (pool, svc, app): (&sqlx::PgPool, &ferroehr::service::FerroEhrService, &Router),
) -> String {
    let (ehr, _) = ehr_with_composition(app).await;
    let nurse = common::basic_person(pool, "nurse").await;
    let uri = format!("{BASE}/ehr/{ehr}/directory");
    let mut preceding = None;
    for (method, name) in [("POST", "first"), ("PUT", "second")] {
        let mut request = Request::builder()
            .method(method)
            .uri(&uri)
            .header(header::AUTHORIZATION, credential("root"))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(uid) = &preceding {
            request = request.header(header::IF_MATCH, format!("\"{uid}\""));
        }
        let request = request
            .body(Body::from(folder(name, &[], &[]).to_string()))
            .expect("a request");
        let (status, headers, body) = common::send(app, request).await;
        assert!(status.is_success(), "{name}: {status} {body}");
        preceding = Some(common::etag_uid(&headers));
    }
    for statement in [
        "UPDATE clinical.ehr SET time_created = '2026-01-01T10:00:00Z' WHERE id = $1::uuid",
        "UPDATE clinical.version SET committed_at = \
             '2026-01-31T10:00:00Z'::timestamptz + make_interval(days => sys_version) \
         WHERE ehr_id = $1::uuid AND kind = 'FOLDER'",
        "UPDATE clinical.vo_head SET committed_at = '2026-02-02T10:00:00Z' \
         WHERE ehr_id = $1::uuid AND kind = 'FOLDER'",
    ] {
        sqlx::query(statement)
            .bind(&ehr)
            .execute(pool)
            .await
            .expect("the record is dated");
    }
    let mut directive = common::access_directive("restriction", &[]);
    directive["applies_to"] = naming(nurse);
    directive["data"] = json!([{ "_type": "ACCESS_DATA_SCOPE",
        "archetypes": [{ "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-FOLDER.generic.v1" }],
        "recorded": { "_type": "DV_INTERVAL",
            "upper": { "_type": "DV_DATE_TIME", "value": "2026-02-01T12:00:00Z" },
            "lower_unbounded": true, "upper_unbounded": false,
            "lower_included": false, "upper_included": true } }]);
    let settings = common::directive_settings(&[directive]);
    common::commit_access_settings(svc, ehr.parse().expect("an EHR id"), settings).await;
    ehr
}

/// The directory of an EHR dates it from the first version the reader may read.
#[tokio::test]
async fn an_ehr_is_dated_by_the_first_version_of_its_directory_it_may_give() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let ehr = ehr_with_directory((&pool, &*svc, &app)).await;
    let dated = last_modified(&app, &format!("{BASE}/ehr/{ehr}"), "nurse").await;
    assert_eq!(dated, http_date(committed(2)));
}

/// For a reader who may read every version, the first version of the directory
/// dates the EHR.
#[tokio::test]
async fn an_ehr_is_dated_by_the_first_version_of_its_directory_for_who_may_read_it() {
    let (_db, pool, svc, app) = Box::pin(app()).await;
    let ehr = ehr_with_directory((&pool, &*svc, &app)).await;
    let dated = last_modified(&app, &format!("{BASE}/ehr/{ehr}"), "psychiatrist").await;
    assert_eq!(dated, http_date(committed(1)));
}
