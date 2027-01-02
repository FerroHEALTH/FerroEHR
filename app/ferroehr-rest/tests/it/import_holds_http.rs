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
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::access_delay_http::{
    PATIENT, PATIENTS, admin, amend, app, commit, composition_uids, ehr_as, patient, patient_with,
    professional, read, send,
};
use crate::common;
use crate::common::EXT;
use crate::smart_extract_http::{extract, item, received, unheld};

/// The extract of the whole record `ehr`, as the professional exports it.
pub(crate) async fn exported(app: &Router, ehr: &str) -> Value {
    let uri = format!("{EXT}/message/export/{ehr}");
    let (status, body) = send(app, "GET", &uri, &professional(), None).await;
    assert_eq!(status, StatusCode::OK, "export: {body}");
    serde_json::from_str(&body).expect("EXTRACT json")
}

/// `extract` with its compositions alone, for an EHR that has its own `EHR_STATUS`.
pub(crate) fn compositions_of(mut extract: Value) -> Value {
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
pub(crate) async fn own_record(app: &Router, pool: &PgPool) -> String {
    let person = common::patient_person(pool, PATIENTS, PATIENT).await;
    ehr_as(app, &professional(), Some(&common::person_status(person))).await
}

/// The rows of the access-delay register for `ehr`.
pub(crate) async fn holds(app: &Router, ehr: &str) -> Vec<Value> {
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

/// The limit of the register [`app`] turns on.
pub(crate) const LIMIT: SignedDuration = SignedDuration::from_hours(72);

/// The moment `hours` before now, in whole seconds.
pub(crate) fn ago(hours: i64) -> Timestamp {
    let now = Timestamp::now().as_second();
    Timestamp::from_second(now - hours * 3600).expect("a moment")
}

/// The version `number` of the object `first` names, committed at the source at `made`:
/// a result, or a deletion without one.
pub(crate) fn version(first: &str, number: u8, made: Timestamp, result: bool) -> Value {
    let uid = first.replace("::1", &format!("::{number}"));
    let mut data = common::ips_canonical_composition();
    data.as_object_mut().expect("a composition").remove("uid");
    let mut version = received(&uid, 9, result.then_some(&data));
    version["commit_audit"]["time_committed"]["value"] = json!(made.to_string());
    version
}

/// A server with the delay on, and the person's EHR on it.
struct Receiver {
    /// Keeps the database.
    _db: testkit::TestDb,
    /// The server.
    app: Router,
    /// The person's EHR.
    ehr: String,
}

impl Receiver {
    async fn new() -> Self {
        let (db, pool, _svc, app) = app(true).await;
        let ehr = own_record(&app, &pool).await;
        Self { _db: db, app, ehr }
    }

    /// Imports `versions` of one composition as `credential`.
    async fn receives(&self, credential: &str, versions: &[Value]) {
        let document = extract(&[item("X_VERSIONED_COMPOSITION", versions)]);
        let (status, body) = send(
            &self.app,
            "POST",
            &format!("{EXT}/message/import/{}", self.ehr),
            credential,
            Some(("application/json", document.to_string())),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "import: {body}");
    }

    /// What the person is answered for the object of the version uid `first`.
    async fn person_reads(&self, first: &str) -> StatusCode {
        let vo = first.split("::").next().expect("an object id");
        read(&self.app, &self.ehr, vo, &patient(&self.ehr)).await
    }

    /// When the one hold of the register began and ends.
    async fn hold(&self) -> (Timestamp, Timestamp) {
        let held = holds(&self.app, &self.ehr).await;
        assert_eq!(held.len(), 1, "{held:?}");
        let at = |member: &str| {
            held[0][member]
                .as_str()
                .and_then(|at| at.parse().ok())
                .expect("a moment")
        };
        (at("withheld_at"), at("withheld_until"))
    }
}

/// A deletion shows the person nothing, so the content that follows it is new here.
#[tokio::test]
async fn a_result_that_follows_an_imported_deletion_is_held() {
    let receiver = Receiver::new().await;
    let first = unheld();
    let deletion = version(&first, 1, ago(2), false);
    receiver.receives(&professional(), &[deletion]).await;
    let result = version(&first, 2, ago(1), true);
    receiver.receives(&professional(), &[result]).await;
    assert_eq!(receiver.person_reads(&first).await, StatusCode::NOT_FOUND);
}

/// Art. 3(3) delays "for a limited period of time": a result the source registered longer
/// ago than the limit is open at once.
#[tokio::test]
async fn a_result_older_than_the_limit_is_open_at_once() {
    let receiver = Receiver::new().await;
    let first = unheld();
    let old = version(&first, 1, ago(100), true);
    receiver.receives(&professional(), &[old]).await;
    assert_eq!(receiver.person_reads(&first).await, StatusCode::OK);
    assert_eq!(
        holds(&receiver.app, &receiver.ehr).await,
        Vec::<Value>::new()
    );
}

/// A recent result is held for the rest of the limit, counted from its registration at the
/// source (Art. 3(1)).
#[tokio::test]
async fn a_recent_result_is_held_for_the_rest_of_the_limit() {
    let receiver = Receiver::new().await;
    let first = unheld();
    let made = ago(10);
    let recent = version(&first, 1, made, true);
    receiver.receives(&professional(), &[recent]).await;
    assert_eq!(receiver.person_reads(&first).await, StatusCode::NOT_FOUND);
    assert_eq!(receiver.hold().await.1, made + LIMIT);
}

/// A source whose clock runs ahead lengthens no hold: it counts from the import.
#[tokio::test]
async fn a_time_ahead_counts_from_the_import() {
    let receiver = Receiver::new().await;
    let first = unheld();
    let ahead = version(&first, 1, ago(-100), true);
    receiver.receives(&professional(), &[ahead]).await;
    let (began, ends) = receiver.hold().await;
    assert_eq!(ends, began + LIMIT);
}

/// A new version of an old document is new data to explain, so the latest one counts.
#[tokio::test]
async fn a_recent_version_of_an_old_document_is_held() {
    let receiver = Receiver::new().await;
    let first = unheld();
    let made = ago(1);
    let versions = [
        version(&first, 1, ago(1000), true),
        version(&first, 2, made, true),
    ];
    receiver.receives(&professional(), &versions).await;
    assert_eq!(receiver.person_reads(&first).await, StatusCode::NOT_FOUND);
    assert_eq!(receiver.hold().await.1, made + LIMIT);
}

/// A version is made no earlier than the one before it, whatever its clock said.
#[tokio::test]
async fn a_version_dated_before_its_predecessor_counts_from_that_one() {
    let receiver = Receiver::new().await;
    let first = unheld();
    let made = ago(1);
    let versions = [
        version(&first, 1, made, true),
        version(&first, 2, ago(1000), true),
    ];
    receiver.receives(&professional(), &versions).await;
    assert_eq!(receiver.hold().await.1, made + LIMIT);
}

/// What the person or a representative committed at the source is not held from them (RM
/// common `AUDIT_DETAILS.committer`: `PARTY_SELF`, `PARTY_RELATED`).
#[tokio::test]
async fn what_the_person_wrote_at_the_source_is_not_held() {
    let receiver = Receiver::new().await;
    let relationship = json!({ "_type": "DV_CODED_TEXT", "value": "mother",
        "defining_code": { "_type": "CODE_PHRASE", "code_string": "10",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" } } });
    for committer in [
        json!({ "_type": "PARTY_SELF" }),
        json!({ "_type": "PARTY_RELATED", "name": "Parent", "relationship": relationship }),
    ] {
        let first = unheld();
        let mut own = version(&first, 1, ago(1), true);
        own["commit_audit"]["committer"] = committer.clone();
        receiver.receives(&professional(), &[own]).await;
        let read = receiver.person_reads(&first).await;
        assert_eq!(read, StatusCode::OK, "{committer}");
    }
}

/// What the person imports into their own record is not held from them, as what they commit
/// is not.
#[tokio::test]
async fn what_the_person_imports_is_not_held() {
    let receiver = Receiver::new().await;
    let first = unheld();
    let recent = version(&first, 1, ago(1), true);
    let person = patient_with(&receiver.ehr, "patient/composition-*.cruds");
    receiver.receives(&person, &[recent]).await;
    assert_eq!(receiver.person_reads(&first).await, StatusCode::OK);
}
