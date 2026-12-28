// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every access to one EHR is recorded against that EHR and the user, end to
//! end over the assembled router, the audit sender and the local Audit Record
//! Repository.
//!
//! A person asking who accessed their record (GDPR Art. 15(1)(c),
//! `docs/law/eu/gdpr/text.html`; EHDS Art. 9(2), `docs/law/eu/ehds/text.html`)
//! is answered by the subject-scoped ITI-81 retrieval, which finds a record
//! An export names its EHR after `/message/export/` rather than `/ehr/`, and
//! its Extract record is written by the service layer; both name the EHR and
//! the user. A read of the restriction register names the EHR in a query
//! parameter, and the service records it with the EHR.

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use http::{Request, StatusCode, header};
use serde_json::Value;
use sqlx::PgPool;

use crate::common;

/// The synthetic patient subject every EHR of the test resolves to.
const SUBJECT: &str = "patient-subject-1";
/// The synthetic user every request of the test authenticates as.
const USER: &str = "archivist";

/// A `GET` of `path` under the base path, as the test's user.
fn get(path: &str) -> Request<Body> {
    Request::get(common::full(path))
        .header(header::AUTHORIZATION, common::basic_credential(USER))
        .body(Body::empty())
        .unwrap()
}

/// An audited app with the local store on and one EHR; returns the EHR id.
async fn app() -> (testkit::TestDb, PgPool, Router, String) {
    common::audited_app(SUBJECT, USER).await
}

/// One stored record: its operation, resource class, resource id, principal
/// and patient.
type Row = (
    Option<String>,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// The stored records `matches` selects, polled until `expected` have landed.
async fn stored(pool: &PgPool, expected: usize, matches: impl Fn(&Row) -> bool) -> Vec<Row> {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT operation, resource_class, resource_id, principal, patient_id \
             FROM audit.access_trail ORDER BY chain_seq",
        )
        .fetch_all(pool)
        .await
        .expect("read the trail");
        let rows: Vec<Row> = rows.into_iter().filter(|row| matches(row)).collect();
        if rows.len() >= expected {
            return rows;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "only {} of {expected} records landed",
            rows.len()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The resources the subject-scoped ITI-81 retrieval answers that `matches`
/// selects, polled until `expected` have landed.
async fn retrieved(app: &Router, expected: usize, matches: impl Fn(&Value) -> bool) -> Vec<Value> {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (status, body) = common::send_body(
            app,
            get(&format!(
                "/fhir/r4/AuditEvent?date=ge2026-01-01&patient={SUBJECT}"
            )),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "subject-scoped retrieval: {body}");
        let bundle: Value = serde_json::from_str(&body).expect("bundle json");
        let found: Vec<Value> = bundle["entry"].as_array().map_or_default(|entries| {
            entries
                .iter()
                .map(|entry| entry["resource"].clone())
                .filter(|resource| matches(resource))
                .collect()
        });
        if found.len() >= expected {
            return found;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "only {} of {expected} records answered: {bundle}",
            found.len()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Whether `resource` carries the REST operation `op` among its subtypes.
fn has_operation(resource: &Value, op: &str) -> bool {
    resource["subtype"]
        .as_array()
        .is_some_and(|subtypes| subtypes.iter().any(|coding| coding["code"] == op))
}

/// The requesting agent's user identifier of `resource`.
fn requestor(resource: &Value) -> Value {
    resource["agent"]
        .as_array()
        .expect("agents")
        .iter()
        .find(|agent| agent["requestor"] == true)
        .expect("an access record names its requestor")["who"]["identifier"]["value"]
        .clone()
}

/// The REST record of an export names the EHR and the user, the Extract
/// record names the user, and the subject-scoped ITI-81 retrieval answers both.
#[tokio::test]
async fn an_export_is_recorded_against_its_ehr_and_its_user() {
    let (_db, pool, app, ehr) = app().await;
    let (status, body) = common::send_body(&app, get(&format!("/message/export/{ehr}"))).await;
    assert_eq!(status, StatusCode::OK, "export: {body}");

    let operation = stored(&pool, 1, |row| {
        row.0.as_deref() == Some("message_export_ehrs")
    })
    .await;
    assert_eq!(operation[0].3.as_deref(), Some(USER), "{operation:?}");
    assert_eq!(operation[0].4.as_deref(), Some(SUBJECT), "{operation:?}");

    let extract = stored(&pool, 1, |row| row.1 == "extract").await;
    assert_eq!(extract[0].2.as_deref(), Some(ehr.as_str()), "{extract:?}");
    assert_eq!(extract[0].3.as_deref(), Some(USER), "{extract:?}");
    assert_eq!(extract[0].4.as_deref(), Some(SUBJECT), "{extract:?}");

    let answered = retrieved(&app, 1, |r| has_operation(r, "message_export_ehrs")).await;
    assert_eq!(requestor(&answered[0]), Value::from(USER));
    let answered = retrieved(&app, 1, |r| {
        r["entity"]
            .as_array()
            .is_some_and(|e| e.iter().any(|entity| entity["name"] == "Export"))
            && !has_operation(r, "message_export_ehrs")
    })
    .await;
    assert_eq!(requestor(&answered[0]), Value::from(USER));
}

/// A read of the restriction register is recorded against the EHR it names
/// in its query, with the user, and the subject-scoped retrieval answers it.
#[tokio::test]
async fn a_restriction_register_read_is_recorded_against_its_ehr() {
    let (_db, pool, app, ehr) = app().await;
    let (status, body) =
        common::send_body(&app, get(&format!("/admin/restriction?ehr_id={ehr}"))).await;
    assert_eq!(status, StatusCode::OK, "register: {body}");

    let read = stored(&pool, 1, |row| {
        row.2.as_deref() == Some("restriction:ehr-wide")
    })
    .await;
    assert_eq!(read[0].3.as_deref(), Some(USER), "{read:?}");
    assert_eq!(read[0].4.as_deref(), Some(SUBJECT), "{read:?}");

    let answered = retrieved(&app, 1, |r| {
        r["entity"].as_array().is_some_and(|e| {
            e.iter()
                .any(|entity| entity["what"]["identifier"]["value"] == "restriction:ehr-wide")
        })
    })
    .await;
    assert_eq!(requestor(&answered[0]), Value::from(USER));
}

/// A read of the research objection, the retention anchor or the held
/// objects is recorded against the EHR it names, with the user (#6690).
#[tokio::test]
async fn a_mark_read_is_recorded_against_its_ehr() {
    let (_db, pool, app, ehr) = app().await;
    for (path, register) in [
        ("/admin/research-objection", "research-objection:ehr-wide"),
        ("/admin/retention/anchor", "retention-anchor:ehr-wide"),
        ("/admin/retention/hold", "retention-hold:ehr-wide"),
    ] {
        let (status, body) = common::send_body(&app, get(&format!("{path}?ehr_id={ehr}"))).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        let read = stored(&pool, 1, |row| row.2.as_deref() == Some(register)).await;
        assert_eq!(read[0].3.as_deref(), Some(USER), "{path}: {read:?}");
        assert_eq!(read[0].4.as_deref(), Some(SUBJECT), "{path}: {read:?}");
    }
}

/// A record names the subject the store holds for its EHR, also where the
/// configured resolver would name another: the write that creates the EHR
/// reads it on its own transaction (#5962) and a read takes it from its own
/// store read (#5990), so neither asks the resolver.
#[tokio::test]
async fn a_record_names_the_stored_subject_over_the_resolvers() {
    const STORED: &str = "patient-subject-stored";
    let (_db, pool, app, _ehr) = app().await;
    let (status, body) = common::send_body(
        &app,
        Request::post(common::full("/ehr"))
            .header(header::AUTHORIZATION, common::basic_credential(USER))
            .header(header::CONTENT_TYPE, "application/json")
            .header("Prefer", "return=representation")
            .body(Body::from(common::subject_status(STORED)))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "EHR create: {body}");
    let ehr = serde_json::from_str::<Value>(&body).expect("EHR json")["ehr_id"]["value"]
        .as_str()
        .expect("ehr_id")
        .to_owned();
    let (status, body) = common::send_body(&app, get(&format!("/ehr/{ehr}"))).await;
    assert_eq!(status, StatusCode::OK, "EHR read: {body}");

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let named = loop {
        let named: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT action, patient_id FROM audit.access_trail \
             WHERE ehr_id::text = $1 ORDER BY chain_seq",
        )
        .bind(&ehr)
        .fetch_all(&pool)
        .await
        .expect("read the trail");
        if ["C", "R"]
            .iter()
            .all(|action| named.iter().any(|(a, _)| a == action))
        {
            break named;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the create and the read are recorded: {named:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    for (action, patient) in &named {
        assert_eq!(
            patient.as_deref(),
            Some(STORED),
            "the {action} record names the stored subject: {named:?}"
        );
    }
}

/// Whether an entity of `resource` is identified by `value`.
fn names(resource: &Value, value: &str) -> bool {
    resource["entity"].as_array().is_some_and(|entities| {
        entities
            .iter()
            .any(|entity| entity["what"]["identifier"]["value"] == value)
    })
}

/// The request id `resource` names (BALP `entity:transaction`).
fn request_of(resource: &Value) -> Value {
    resource["entity"]
        .as_array()
        .expect("entities")
        .iter()
        .find(|entity| entity["type"]["code"] == "XrequestId")
        .expect("the record names its request")["what"]["identifier"]["value"]
        .clone()
}

/// The operation record of a restriction of one document names the document,
/// the EHR and the patient, and shares its request with the record of the act
/// (#8365).
#[tokio::test]
async fn a_restriction_of_one_document_names_its_record_in_both_records() {
    let (_db, _pool, app, ehr) = app().await;
    let (status, body) = common::send_body(&app, get(&format!("/ehr/{ehr}/ehr_status"))).await;
    assert_eq!(status, StatusCode::OK, "EHR_STATUS: {body}");
    let status_uid = serde_json::from_str::<Value>(&body).expect("status json")["uid"]["value"]
        .as_str()
        .expect("uid")
        .to_owned();
    let vo = status_uid.split("::").next().expect("an object id");
    let (status, body) = common::send_body(
        &app,
        Request::post(common::full("/admin/restriction"))
            .header(header::AUTHORIZATION, common::basic_credential(USER))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({ "ehr_id": ehr, "vo_id": vo, "ground": "gdpr-18-1-a" })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "restriction: {body}");

    let restricted = format!("restriction:{vo}");
    let records = retrieved(&app, 2, |r| names(r, &restricted)).await;
    assert_eq!(records.len(), 2, "the act and its operation: {records:?}");
    let operation = records
        .iter()
        .find(|r| has_operation(r, "admin_restrict_processing"))
        .expect("the operation's record");
    assert!(names(operation, &ehr), "it names the EHR: {operation}");
    assert!(
        names(operation, SUBJECT),
        "it names the patient: {operation}"
    );
    assert_eq!(request_of(&records[0]), request_of(&records[1]));
}
