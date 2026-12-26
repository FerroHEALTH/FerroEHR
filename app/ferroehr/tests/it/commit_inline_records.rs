// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the audit store shares the clinical database, a recorded clinical
//! write inserts its access-log entries in its own transaction (#7557): the
//! write and its record commit together, by one commit, or neither does, and
//! no reservation holds them. No openEHR spec governs the audit storage: our
//! own design.

#![expect(
    clippy::disallowed_methods,
    reason = "a test reads rows and ends a backend on raw pool connections, outside any request"
)]

use std::sync::Arc;
use std::time::Duration;

use ferroehr::db::domain::DomainPools;
use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::system_log::config::AuditConfig;
use ferroehr::system_log::event::{
    AuditEvent, EventActionCode, EventOutcome, EventType, ObjectClass,
};
use ferroehr::system_log::recorder::{WriteFacts, WriteRecorder, with_recorder};
use ferroehr::system_log::sender;
use ferroehr::versioning::change::Committed;
use sqlx::PgPool;

use crate::fixtures::{composition, uv};

/// A service over the test database whose writes are recorded, built by
/// `build` from the bare service.
async fn audited_with(
    pool: &PgPool,
    build: impl FnOnce(FerroEhrService) -> FerroEhrService,
) -> Arc<FerroEhrService> {
    let config = AuditConfig {
        enabled: true,
        ..AuditConfig::default()
    };
    let (sender, handle) = sender::start(config, None, pool.clone())
        .await
        .expect("the audit sender");
    drop(handle);
    Arc::new(build(
        FerroEhrService::new(&DomainPools::from_shared(pool)).with_audit(sender),
    ))
}

/// A recorder primed as a protocol adapter primes it: one operation record of
/// a write, which writes an access-log entry.
fn primed() -> WriteRecorder {
    let recorder = WriteRecorder::default();
    recorder.prime(Arc::new(|facts: &WriteFacts| {
        let mut event = AuditEvent::new(
            EventActionCode::Update,
            ObjectClass::Composition,
            EventOutcome::Success,
        );
        event.event_type = Some(EventType::rest("composition_update"));
        "clinician-7".clone_into(&mut event.user_id);
        event.ehr_id.clone_from(&facts.ehr_id);
        event.object_id.clone_from(&facts.object_id);
        vec![event]
    }));
    recorder
}

/// Runs `write` as a request primed with [`primed`]; its outcome and its
/// recorder.
async fn recorded<T, F>(write: F) -> (T, WriteRecorder)
where
    F: Future<Output = T>,
{
    let recorder = primed();
    let outcome = Box::pin(ferroehr::db::acquire::request_scope(with_recorder(
        recorder.clone(),
        write,
    )))
    .await;
    (outcome, recorder)
}

/// An EHR with one COMPOSITION, committed unrecorded.
async fn object(svc: &FerroEhrService) -> (EhrId, Committed) {
    let ehr = crate::fixtures::create_ehr(svc).await;
    let created = Box::pin(svc.create_composition(ehr, uv(&composition("v1"), "249", None)))
        .await
        .expect("the first version");
    (ehr, created)
}

/// The transaction id of each access-log entry, in id order.
async fn entry_xids(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT xmin::text FROM audit.access_log_entry ORDER BY id")
        .fetch_all(pool)
        .await
        .expect("the entries")
}

/// The transaction id of `sql`'s one row, `$1` bound to `id`.
async fn xid_of(pool: &PgPool, sql: &str, id: uuid::Uuid) -> String {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("the row's transaction id")
}

/// The newest version of the object `committed` wrote, by its transaction id.
async fn version_xid(pool: &PgPool, committed: &Committed) -> String {
    xid_of(
        pool,
        "SELECT xmin::text FROM clinical.version WHERE vo_id = $1 \
         ORDER BY sys_version DESC LIMIT 1",
        committed.vo_id.0,
    )
    .await
}

/// How many versions the object `committed` names holds.
async fn versions(pool: &PgPool, committed: &Committed) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM clinical.version WHERE vo_id = $1")
        .bind(committed.vo_id.0)
        .fetch_one(pool)
        .await
        .expect("the versions")
}

/// Asserts that nothing holds an entry and no domain holds a reservation.
async fn nothing_reserved(pool: &PgPool, recorder: &WriteRecorder) {
    assert!(
        recorder.reserved().is_empty(),
        "the write took no reservation"
    );
    let held: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_hold")
        .fetch_one(pool)
        .await
        .expect("the holds");
    assert_eq!(held, 0, "no entry is held");
    let reserved: i64 = sqlx::query_scalar("SELECT count(*) FROM clinical.audit_reservation")
        .fetch_one(pool)
        .await
        .expect("the reservations");
    assert_eq!(reserved, 0, "no reservation is committed");
}

/// A recorded COMPOSITION update commits its entry in the transaction that
/// commits the version, with no reservation.
#[tokio::test]
async fn a_recorded_update_commits_its_entry_with_its_version() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = audited_with(&pool, |svc| svc).await;
    let (ehr, created) = object(&svc).await;
    let request = uv(&composition("recorded"), "251", None);
    let writer = Arc::clone(&svc);
    let (outcome, recorder) =
        recorded(
            async move { Box::pin(writer.update_composition(ehr, created.vo_id, request)).await },
        )
        .await;
    let committed = outcome.expect("the recorded update commits");
    assert!(
        recorder.holds_operation_record(),
        "the write recorded the operation"
    );
    nothing_reserved(&pool, &recorder).await;
    assert_eq!(
        entry_xids(&pool).await,
        vec![version_xid(&pool, &committed).await],
        "its one entry commits in the version's transaction"
    );
}

/// A recorded EHR create commits its entry in the transaction that creates
/// the EHR.
#[tokio::test]
async fn a_recorded_ehr_create_commits_its_entry_with_the_ehr() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = audited_with(&pool, |svc| svc).await;
    let writer = Arc::clone(&svc);
    let (outcome, recorder) =
        recorded(async move { Box::pin(writer.create_ehr_meta(WriteRequest::new(None))).await })
            .await;
    let (ehr, _) = outcome.expect("the recorded create commits");
    nothing_reserved(&pool, &recorder).await;
    let ehr_xid = xid_of(
        &pool,
        "SELECT xmin::text FROM clinical.ehr WHERE id = $1",
        ehr.0,
    )
    .await;
    assert_eq!(
        entry_xids(&pool).await,
        vec![ehr_xid],
        "its one entry commits in the EHR's transaction"
    );
}

/// A recorded `EHR_STATUS` update and a recorded directory create each
/// commit their entry in the transaction that commits their version.
#[tokio::test]
async fn a_recorded_status_and_directory_write_commit_their_entries_with_them() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = audited_with(&pool, |svc| svc).await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let writer = Arc::clone(&svc);
    let ((), status) =
        recorded(async move { crate::fixtures::set_not_queryable(&writer, ehr).await }).await;
    nothing_reserved(&pool, &status).await;
    let status_xid = xid_of(
        &pool,
        "SELECT xmin::text FROM clinical.version WHERE ehr_id = $1 AND kind = 'EHR_STATUS' \
         ORDER BY committed_at DESC LIMIT 1",
        ehr.0,
    )
    .await;
    assert_eq!(
        entry_xids(&pool).await,
        vec![status_xid.clone()],
        "the status update's entry"
    );
    let request = uv(&crate::fixtures::folder("root"), "249", None);
    let writer = Arc::clone(&svc);
    let (outcome, directory) =
        recorded(async move { Box::pin(writer.create_directory(ehr, request)).await }).await;
    outcome.expect("the recorded directory create commits");
    nothing_reserved(&pool, &directory).await;
    let folder_xid = xid_of(
        &pool,
        "SELECT xmin::text FROM clinical.version WHERE ehr_id = $1 AND kind = 'FOLDER' \
         ORDER BY committed_at DESC LIMIT 1",
        ehr.0,
    )
    .await;
    assert_eq!(
        entry_xids(&pool).await,
        vec![status_xid, folder_xid],
        "each write's entry commits in its own version's transaction"
    );
}

/// Unconditioned updates that all judged version 1 each commit one entry, in
/// its own version's transaction: an attempt judged again rolled back its
/// entries with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_judged_again_commits_one_entry() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = audited_with(&pool, |svc| svc).await;
    let (ehr, created) = object(&svc).await;
    let mut hold = pool.begin().await.expect("begin the hold");
    sqlx::query("SELECT 1 FROM ehr WHERE id = $1 FOR UPDATE")
        .bind(ehr)
        .execute(&mut *hold)
        .await
        .expect("hold the EHR row");
    let tasks: Vec<_> = (0..4)
        .map(|n| {
            let writer = Arc::clone(&svc);
            let request = uv(&composition(&format!("writer {n}")), "251", None);
            let vo = created.vo_id;
            tokio::spawn(recorded(async move {
                Box::pin(writer.update_composition(ehr, vo, request)).await
            }))
        })
        .collect();
    testkit::lock_waits::queued(&pool, 4)
        .await
        .expect("every write waits on the hold");
    hold.commit().await.expect("release the hold");
    let mut xids = Vec::new();
    for task in tasks {
        let (outcome, recorder) = task.await.expect("the writer completes");
        outcome.expect("every unconditioned update commits");
        nothing_reserved(&pool, &recorder).await;
    }
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT xmin::text FROM clinical.version WHERE vo_id = $1 AND sys_version > 1",
    )
    .bind(created.vo_id.0)
    .fetch_all(&pool)
    .await
    .expect("the versions written");
    xids.extend(rows);
    xids.sort_unstable();
    let mut entries = entry_xids(&pool).await;
    entries.sort_unstable();
    assert_eq!(
        entries, xids,
        "one entry per committed version, in its transaction"
    );
}

/// A recorded update whose one statement is ended while it waits for the
/// EHR row, as a crash would end it, leaves neither its version nor its
/// entry: the statement that writes the version writes the entry too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_ended_in_its_statement_leaves_neither_write_nor_record() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = audited_with(&pool, |svc| svc).await;
    let (ehr, created) = object(&svc).await;
    let mut hold = pool.begin().await.expect("begin the hold");
    sqlx::query("SELECT 1 FROM ehr WHERE id = $1 FOR UPDATE")
        .bind(ehr)
        .execute(&mut *hold)
        .await
        .expect("hold the EHR row");
    let writer = Arc::clone(&svc);
    let request = uv(&composition("ended"), "251", None);
    let vo = created.vo_id;
    let task = tokio::spawn(recorded(async move {
        Box::pin(writer.update_composition(ehr, vo, request)).await
    }));
    let mut ended: Vec<bool> = Vec::new();
    for _ in 0..100 {
        ended = sqlx::query_scalar(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock' \
               AND pid <> pg_backend_pid()",
        )
        .fetch_all(&pool)
        .await
        .expect("end the waiting statement");
        if !ended.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        ended,
        vec![true],
        "the write's one statement waited and was ended"
    );
    hold.commit().await.expect("release the hold");
    let (outcome, _) = task.await.expect("the writer completes");
    let refused: Result<Committed, ServiceError> = outcome;
    assert!(refused.is_err(), "the ended write fails");
    assert_eq!(versions(&pool, &created).await, 1, "no version is written");
    assert!(entry_xids(&pool).await.is_empty(), "no entry is written");
}

/// A write whose intake names a shared part the store no longer holds runs
/// its transaction again with every part as text: it commits with exactly
/// one entry.
#[tokio::test]
async fn a_write_sends_again_a_shared_part_the_store_lost() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = audited_with(&pool, |svc| svc).await;
    let (ehr, created) = object(&svc).await;
    for n in 0..2 {
        if n == 1 {
            sqlx::query("DELETE FROM audit.access_log_shared")
                .execute(&pool)
                .await
                .expect("lose the shared parts");
        }
        let request = uv(&composition(&format!("recorded {n}")), "251", None);
        let writer = Arc::clone(&svc);
        let vo = created.vo_id;
        let (outcome, _) =
            recorded(async move { Box::pin(writer.update_composition(ehr, vo, request)).await })
                .await;
        let committed = outcome.expect("the recorded update commits");
        assert_eq!(
            entry_xids(&pool).await.last(),
            Some(&version_xid(&pool, &committed).await),
            "the entry commits with its version"
        );
    }
    assert_eq!(entry_xids(&pool).await.len(), 2, "one entry per write");
}
