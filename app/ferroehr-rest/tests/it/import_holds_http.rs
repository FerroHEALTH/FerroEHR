// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an EHR Extract import withholds from the person: Regulation (EU) 2025/327
//! Art. 3(3) beside the import routes (`docs/law/eu/ehds/text.html`).
//!
//! The Regulation lets access be delayed "until a health professional is able to
//! properly communicate and explain" the data, and the person can read at the
//! receiver what nobody explained yet. So this server's own categories hold what an
//! import lands as they hold what a commit creates. No openEHR spec governs it: our
//! own design/extension.

use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_delay_http::{
    PATIENT, PATIENTS, admin, amend, app, commit, composition_uids, ehr_as, patient, professional,
    read, send,
};
use crate::common;
use crate::common::EXT;

/// The extract of the whole record `ehr`, as the professional exports it.
async fn exported(app: &Router, ehr: &str) -> Value {
    let uri = format!("{EXT}/message/export/{ehr}");
    let (status, body) = send(app, "GET", &uri, &professional(), None).await;
    assert_eq!(status, StatusCode::OK, "export: {body}");
    serde_json::from_str(&body).expect("EXTRACT json")
}

/// `extract` with its compositions alone, for an EHR that has its own `EHR_STATUS`.
fn compositions_of(mut extract: Value) -> Value {
    extract["chapters"][0]["items"]
        .as_array_mut()
        .expect("the items of the chapter")
        .retain(|item| item["item"]["_type"] == "X_VERSIONED_COMPOSITION");
    extract
}

/// The professional's import of `extract` at the route `path`.
async fn import(app: &Router, path: &str, extract: &Value) -> (StatusCode, String) {
    send(
        app,
        "POST",
        &format!("{EXT}/message/import{path}"),
        &professional(),
        Some(("application/json", extract.to_string())),
    )
    .await
}

/// The EHR of the person at this server; its id.
async fn own_record(app: &Router, pool: &PgPool) -> String {
    let person = common::patient_person(pool, PATIENTS, PATIENT).await;
    ehr_as(app, &professional(), Some(&common::person_status(person))).await
}

/// The rows of the access-delay register for `ehr`.
async fn holds(app: &Router, ehr: &str) -> Vec<Value> {
    let uri = format!("{EXT}/admin/access-delay?ehr_id={ehr}");
    let (status, body) = send(app, "GET", &uri, &professional(), None).await;
    assert_eq!(status, StatusCode::OK, "the register: {body}");
    serde_json::from_str::<Value>(&body).expect("register json")["access_delays"]
        .as_array()
        .expect("the rows")
        .clone()
}

/// Regulation (EU) 2025/327 Art. 3(3): a result of a held category that an import
/// lands in the person's record is absent for the person and there for the
/// professional, until one releases it.
#[tokio::test]
async fn an_imported_result_of_a_held_category_is_withheld_until_it_is_released() {
    let (_source_db, _, _, source) = app(false).await;
    let from = ehr_as(&source, &professional(), None).await;
    let vo = commit(&source, &from).await;
    let extract = compositions_of(exported(&source, &from).await);

    let (_db, pool, _svc, target) = app(true).await;
    let ehr = own_record(&target, &pool).await;
    let person = patient(&ehr);
    let (status, body) = import(&target, &format!("/{ehr}"), &extract).await;
    assert!(status.is_success(), "import: {status} {body}");

    assert_eq!(
        read(&target, &ehr, &vo, &professional()).await,
        StatusCode::OK
    );
    assert_eq!(
        read(&target, &ehr, &vo, &person).await,
        StatusCode::NOT_FOUND,
        "nobody explained the result here"
    );
    assert_eq!(
        composition_uids(&target, &ehr, &person).await,
        Vec::<String>::new()
    );

    let released = json!({ "ehr_id": ehr, "vo_id": vo });
    let (status, body) = admin(&target, "access-delay/release", &released).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");
    assert_eq!(read(&target, &ehr, &vo, &person).await, StatusCode::OK);
}

/// The clone of a whole record holds its results as an import into a record does.
#[tokio::test]
async fn a_cloned_record_holds_its_results_of_a_held_category() {
    let (_source_db, _, _, source) = app(false).await;
    let ehr = ehr_as(&source, &professional(), None).await;
    let vo = commit(&source, &ehr).await;
    let extract = exported(&source, &ehr).await;

    let (_db, _pool, _svc, target) = app(true).await;
    let (status, body) = import(&target, "", &extract).await;
    assert_eq!(status, StatusCode::CREATED, "clone: {body}");

    let held = holds(&target, &ehr).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0]["vo_id"], vo.as_str(), "{held:?}");
    assert_eq!(held[0]["basis"], "category", "{held:?}");
}

/// A later version another system sends leaves a released result readable, as an
/// amendment made here does.
#[tokio::test]
async fn a_later_receipt_leaves_a_released_result_readable() {
    let (_source_db, source_pool, _, source) = app(false).await;
    let from = ehr_as(&source, &professional(), None).await;
    let vo = commit(&source, &from).await;
    let first = compositions_of(exported(&source, &from).await);
    amend(&source, &source_pool, &from, &vo).await;
    let mut second = compositions_of(exported(&source, &from).await);
    second["chapters"][0]["items"][0]["item"]["versions"]
        .as_array_mut()
        .expect("the versions")
        .retain(|version| {
            version["uid"]["value"]
                .as_str()
                .is_some_and(|uid| uid.ends_with("::2"))
        });

    let (_db, pool, _svc, target) = app(true).await;
    let ehr = own_record(&target, &pool).await;
    let person = patient(&ehr);
    let path = format!("/{ehr}");
    let (status, body) = import(&target, &path, &first).await;
    assert!(status.is_success(), "first import: {status} {body}");
    let released = json!({ "ehr_id": ehr, "vo_id": vo });
    let (status, body) = admin(&target, "access-delay/release", &released).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "release: {body}");

    let (status, body) = import(&target, &path, &second).await;
    assert!(status.is_success(), "second import: {status} {body}");
    assert_eq!(read(&target, &ehr, &vo, &person).await, StatusCode::OK);
    assert_eq!(holds(&target, &ehr).await.len(), 1);
}

/// With the register off, an import withholds nothing (Art. 3(1)).
#[tokio::test]
async fn an_import_where_the_delay_is_off_withholds_nothing() {
    let (_source_db, _, _, source) = app(true).await;
    let from = ehr_as(&source, &professional(), None).await;
    let vo = commit(&source, &from).await;
    let extract = compositions_of(exported(&source, &from).await);

    let (_db, pool, _svc, target) = app(false).await;
    let ehr = own_record(&target, &pool).await;
    let (status, body) = import(&target, &format!("/{ehr}"), &extract).await;
    assert!(status.is_success(), "import: {status} {body}");
    assert_eq!(
        read(&target, &ehr, &vo, &patient(&ehr)).await,
        StatusCode::OK
    );
    assert_eq!(holds(&target, &ehr).await, Vec::<Value>::new());
}
