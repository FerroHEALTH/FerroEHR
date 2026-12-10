// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A commit whose shared audit part another transaction stores first (#7435).
//! On PostgreSQL 19 the commit chain finds or stores the part with
//! `ON CONFLICT DO SELECT`; on 18 the store inserts it with `DO NOTHING` in a
//! statement before the chain and reads it inside. Either way a commit that
//! waits on a concurrent writer of its part names that writer's row once it
//! commits, and never fails or stores no part. No openEHR spec governs how a
//! commit stores its audit: our own design.

#![expect(
    clippy::disallowed_methods,
    reason = "a test holds a row on a raw pool connection, outside any request"
)]

use std::sync::Arc;
use std::time::Duration;

use ferroehr::db::domain::DomainPools;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::version_update::WriteRequest;

/// Waits until a session of `db` waits on a lock.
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
            "the commit reaches its part and waits on the other row"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The ids of the shared parts `db` holds, and the shared part each commit
/// audit names.
async fn parts(db: &testkit::TestDb) -> (Vec<i32>, Vec<i32>) {
    let stored = sqlx::query_scalar("SELECT id FROM commit_audit_shared ORDER BY id")
        .fetch_all(&db.pool())
        .await
        .expect("read the shared parts");
    let named = sqlx::query_scalar("SELECT shared FROM commit_audit_facts ORDER BY shared")
        .fetch_all(&db.pool())
        .await
        .expect("read the parts the audits name");
    (stored, named)
}

/// A create whose shared part another transaction inserts, held uncommitted
/// until the create waits on it, commits once that transaction commits and
/// names the other transaction's row.
#[tokio::test]
async fn a_commit_whose_part_commits_under_it_names_that_row() {
    let (seed, seeding) = crate::fixtures::service().await;
    Box::pin(seeding.create_ehr_with_id_meta(EhrId(uuid::Uuid::now_v7()), WriteRequest::new(None)))
        .await
        .expect("the seeding create commits");
    let (digest, system_id, description, committer): (
        Vec<u8>,
        String,
        Option<serde_json::Value>,
        Option<serde_json::Value>,
    ) = sqlx::query_as("SELECT digest, system_id, description, committer FROM commit_audit_shared")
        .fetch_one(&seed.pool())
        .await
        .expect("the create stored one part");

    let (db, svc) = crate::fixtures::service().await;
    let svc = Arc::new(svc);
    let mut other = db.pool().begin().await.expect("begin the other writer");
    let held: i32 = sqlx::query_scalar(
        "INSERT INTO commit_audit_shared (digest, system_id, description, committer) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(&digest)
    .bind(&system_id)
    .bind(&description)
    .bind(&committer)
    .fetch_one(&mut *other)
    .await
    .expect("the other writer inserts the part");
    let create = {
        let svc = Arc::clone(&svc);
        tokio::spawn(async move {
            Box::pin(
                svc.create_ehr_with_id_meta(EhrId(uuid::Uuid::now_v7()), WriteRequest::new(None)),
            )
            .await
        })
    };
    queued(&db).await;
    other.commit().await.expect("commit the other writer");
    create
        .await
        .expect("the create runs")
        .expect("the create commits on the part the other writer stored");
    let (stored, named) = parts(&db).await;
    assert_eq!(stored, [held], "the create stored no part of its own");
    assert!(
        !named.is_empty() && named.iter().all(|part| *part == held),
        "every audit of the create names the other writer's part: {named:?}"
    );
}

/// Creates on services that each see their part for the first time, run at
/// once, all commit and name one stored part.
#[tokio::test]
async fn concurrent_first_commits_of_one_part_all_commit_on_one_row() {
    const CREATES: usize = 16;
    let db = testkit::db().await.expect("testkit database");
    let creates: Vec<_> =
        (0..CREATES)
            .map(|_| {
                let svc = FerroEhrService::new(&DomainPools::from_shared(&db.pool()));
                tokio::spawn(async move {
                    Box::pin(svc.create_ehr_with_id_meta(
                        EhrId(uuid::Uuid::now_v7()),
                        WriteRequest::new(None),
                    ))
                    .await
                    .map(|_| ())
                })
            })
            .collect();
    for create in creates {
        create
            .await
            .expect("the create runs")
            .expect("every first commit of the part commits");
    }
    let (stored, named) = parts(&db).await;
    let [part] = stored[..] else {
        panic!("one part is stored, got {stored:?}");
    };
    assert!(
        named.len() >= CREATES && named.iter().all(|id| *id == part),
        "every audit of every create names the one part: {named:?}"
    );
}
