// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR Extract counts the versions its requestor may read: Regulation (EU)
//! 2025/327 Art. 8 goes before the RM EHR Extract `x_versioned_object.adoc`, which
//! counts those of the original object. The count, the versions and the revision
//! history beside them agree. That order is our own design.

use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};

use crate::access_evaluator_http::{app, ehr_with_composition, naming, send};
use crate::common::{self, EXT};
use crate::controller_rules_http::IPS;
use crate::import_rules_http::{import, new_object};

/// The template the settings of the EHR keep from the nurse.
const KEPT: &str = "Another.v1";

/// An EHR with one COMPOSITION in the versions `templates`, whose settings keep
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
    let (status, body) = import(app, &format!("/{ehr}"), "psychiatrist", &[object]).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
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
