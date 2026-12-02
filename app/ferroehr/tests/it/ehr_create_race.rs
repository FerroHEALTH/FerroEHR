// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An EHR create whose id or subject another transaction takes while its
//! guarded statement runs (#6836). The statement's snapshot sees neither
//! row, its insert skips the conflict the other transaction committed, so it
//! writes nothing and names no `409`; the create is judged again from a
//! fresh gate read and answers the `409` a create arriving after the other
//! one answers (ITS-REST EHR API `409_EHR_with_id` and `409_EHR`). No openEHR
//! spec governs how a create is run against the database: our own design.

#![expect(
    clippy::disallowed_methods,
    reason = "a test holds rows on raw pool connections, outside any request"
)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use ferroehr::error::ServiceError;
use ferroehr::error::refusal::{Clash, Refusal};
use ferroehr::ids::EhrId;
use ferroehr::service::version_update::WriteRequest;

use crate::typed_body::typed;

/// The subject namespace of the raced subject.
const NAMESPACE: &str = "patients";

/// An `EHR_STATUS` naming the subject `id` in [`NAMESPACE`].
fn status(id: &str) -> serde_json::Value {
    json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID",
                              "value": "openEHR-EHR-EHR_STATUS.generic.v1" },
            "rm_version": "1.2.0"
        },
        "name": { "_type": "DV_TEXT", "value": "EHR Status" },
        "subject": {
            "_type": "PARTY_SELF",
            "external_ref": {
                "_type": "PARTY_REF",
                "namespace": NAMESPACE,
                "type": "PERSON",
                "id": { "_type": "HIER_OBJECT_ID", "value": id }
            }
        },
        "is_queryable": true,
        "is_modifiable": true
    })
}

/// Waits until a session of `db` waits on a lock: the create's statement,
/// queued behind the uncommitted row of the other transaction.
async fn queued(db: &testkit::TestDb) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&db.pool())
        .await
        .expect("read the waiting sessions");
        if waiting > 0 {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the create reaches its statement and waits on the other row"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The versions stored in `ehr`.
async fn versions(db: &testkit::TestDb, ehr: EhrId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM version WHERE ehr_id = $1")
        .bind(ehr)
        .fetch_one(&db.pool())
        .await
        .expect("count the versions")
}

/// A create of an id another transaction inserts, held uncommitted until
/// the create's statement waits on it, answers `409` naming the taken id
/// once that transaction commits, and writes nothing of its own.
#[tokio::test]
async fn a_create_whose_id_commits_under_its_statement_answers_409() {
    let (db, svc) = crate::fixtures::service().await;
    let svc = Arc::new(svc);
    let id = EhrId(uuid::Uuid::now_v7());
    let mut other = db.pool().begin().await.expect("begin the other create");
    sqlx::query("INSERT INTO ehr (id, system_id) VALUES ($1, 'other.system')")
        .bind(id)
        .execute(&mut *other)
        .await
        .expect("insert the other EHR");
    let create = {
        let svc = Arc::clone(&svc);
        tokio::spawn(async move {
            Box::pin(svc.create_ehr_with_id_meta(id, WriteRequest::new(None))).await
        })
    };
    queued(&db).await;
    other.commit().await.expect("commit the other create");
    let answer = create.await.expect("the create runs");
    let Err(ServiceError::Conflict(Refusal {
        kind: Clash::DuplicateEhrId,
        message,
        ..
    })) = &answer
    else {
        panic!("the create answers 409 for the taken id, got {answer:?}");
    };
    assert_eq!(message, &format!("EHR {id} already exists"));
    assert_eq!(versions(&db, id).await, 0, "the create wrote no version");
}

/// A create of a subject another transaction gives its EHR, held
/// uncommitted until the create's statement waits on it, answers `409`
/// naming the subject once that transaction commits, and writes no EHR.
#[tokio::test]
async fn a_create_whose_subject_commits_under_its_statement_answers_409() {
    let (db, svc) = crate::fixtures::service().await;
    let svc = Arc::new(svc);
    let subject = "patient-raced";
    let mut other = db.pool().begin().await.expect("begin the other create");
    sqlx::query(
        "INSERT INTO ehr (id, system_id, subject_id, subject_namespace) \
         VALUES ($1, 'other.system', $2, $3)",
    )
    .bind(EhrId(uuid::Uuid::now_v7()))
    .bind(subject)
    .bind(NAMESPACE)
    .execute(&mut *other)
    .await
    .expect("insert the other EHR");
    let id = EhrId(uuid::Uuid::now_v7());
    let create = {
        let svc = Arc::clone(&svc);
        tokio::spawn(async move {
            let request = WriteRequest::new(Some(typed(&status(subject))));
            Box::pin(svc.create_ehr_with_id_meta(id, request)).await
        })
    };
    queued(&db).await;
    other.commit().await.expect("commit the other create");
    let answer = create.await.expect("the create runs");
    let Err(ServiceError::Conflict(Refusal {
        kind: Clash::EhrForSubject,
        message,
        ..
    })) = &answer
    else {
        panic!("the create answers 409 for the owned subject, got {answer:?}");
    };
    assert_eq!(
        message,
        &format!("an EHR already exists for subject {subject}@{NAMESPACE}")
    );
    let created: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM ehr WHERE id = $1)")
        .bind(id)
        .fetch_one(&db.pool())
        .await
        .expect("read the EHR");
    assert!(!created, "the create wrote no EHR");
    assert_eq!(versions(&db, id).await, 0, "the create wrote no version");
}
