// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit intake and the sealer (#5747, #5745, #6242): writers put
//! entries into the append-only log without waiting on any head, sealers on
//! several replicas seal them into one run of windows, and the windows they
//! leave verify, every derived column equal to its derivation and every
//! window signed.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ferroehr::access_log::frontier::Frontier;
use ferroehr::access_log::intake::{IndexRow, IntakeEntry, take_in};
use ferroehr::access_log::store::{AccessLogStore, canonical_form};
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use sqlx::{Connection, PgPool};

use crate::access_log_checkpoint::{checkpoints, entry, generate_key, keyring};

/// The system the entries of these tests name.
const SYSTEM: &str = "cdr-intake.example.org";

/// The EHR the entries of these tests name.
const EHR: &str = "7d44b88c-4199-4bad-97dc-0000000000e1";

/// Writes the entries `numbers` into the intake, one transaction each.
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
pub(crate) async fn write(pool: &PgPool, numbers: impl Iterator<Item = u32>) {
    for n in numbers {
        let mut conn = pool.acquire().await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        let intake = IntakeEntry::of(&mut entry(n, SYSTEM, EHR), None).expect("a stored form");
        take_in(
            &mut tx,
            &[intake],
            None,
            &BTreeSet::new(),
            &ferroehr::access_log::intake::tokens::KnownTokens::default(),
            ferroehr::system_log::config::ReadDurability::BeforeAnswer,
        )
        .await
        .expect("the intake write");
        tx.commit().await.expect("commit");
    }
}

/// Four writers and three sealers, each sealer as another replica would run
/// it, leave one run of windows: every entry in exactly one window, the
/// windows following one another from the first id with no id between, every
/// window and derived column checked by the verifier, and each window's seal
/// a checkpoint that verifies under the key.
#[tokio::test]
async fn sealers_on_several_replicas_keep_one_run_of_windows() {
    let db = testkit::db().await.expect("testkit database");
    sealers_keep_one_run(&db.pool()).await;
}

/// The run of [`sealers_on_several_replicas_keep_one_run_of_windows`] forty
/// times over, each on a fresh store, so a frontier that lets a window pass
/// a write still in flight is caught: such a frontier failed about one run in
/// eleven (#6242).
#[tokio::test]
async fn sealers_keep_one_run_of_windows_forty_times_over() {
    // NOTE: (#6242), a snapshot's xmax is one past the newest ended xid, so a write still
    // running can hold an xid at or above it; the frontier marks by an xid it takes itself.
    for _ in 0..40 {
        let db = testkit::db().await.expect("testkit database");
        sealers_keep_one_run(&db.pool()).await;
    }
}

/// Four writers and three sealers on `pool` leave one run of windows that
/// seals every entry once and verifies.
#[expect(
    clippy::disallowed_methods,
    reason = "a test moves the frontier on a raw pool connection, outside any request"
)]
async fn sealers_keep_one_run(pool: &PgPool) {
    let pool = pool.clone();
    let log = Arc::new(checkpoints(&pool, SYSTEM, keyring(&generate_key())));
    let writing = Arc::new(AtomicBool::new(true));

    let mut sealers = tokio::task::JoinSet::new();
    for _ in 0..3 {
        let log = Arc::clone(&log);
        let writing = Arc::clone(&writing);
        let pool = pool.clone();
        sealers.spawn(async move {
            let mut frontier = Frontier::default();
            while writing.load(Ordering::Acquire) {
                let reached = {
                    let mut conn = pool.acquire().await.expect("a connection");
                    frontier
                        .round(&mut conn)
                        .await
                        .expect("a frontier round")
                        .access_log
                };
                log.store()
                    .seal_to(&ferroehr::access_log::seal::ACCESS_LOG, reached)
                    .await
                    .expect("a sealing round");
                tokio::task::yield_now().await;
            }
        });
    }
    let mut writers = tokio::task::JoinSet::new();
    for writer in 0..4_u32 {
        let pool = pool.clone();
        writers.spawn(async move { write(&pool, (0..50).map(|i| writer * 1000 + i)).await });
    }
    while let Some(written) = writers.join_next().await {
        written.expect("a writer");
    }
    writing.store(false, Ordering::Release);
    while let Some(round) = sealers.join_next().await {
        round.expect("a sealer");
    }
    log.store()
        .seal_committed(&ferroehr::access_log::seal::ACCESS_LOG)
        .await
        .expect("every committed entry is sealed");

    let windows: Vec<(i64, i64, i32)> = sqlx::query_as(
        "SELECT first_id, last_id, entries FROM audit.access_log_seal ORDER BY window_no",
    )
    .fetch_all(&pool)
    .await
    .expect("the windows");
    let mut next = 1;
    for (first, last, _) in &windows {
        assert_eq!(*first, next, "the windows follow one another: {windows:?}");
        next = last + 1;
    }
    let sealed: i64 = windows
        .iter()
        .map(|(_, _, entries)| i64::from(*entries))
        .sum();
    assert_eq!(sealed, 200, "every entry sealed once");
    let uids: BTreeSet<String> =
        sqlx::query_scalar("SELECT uid::text FROM audit.access_log_record")
            .fetch_all(&pool)
            .await
            .expect("the uids")
            .into_iter()
            .collect();
    assert_eq!(uids.len(), 200, "every entry written once");
    let findings = log
        .store()
        .verify_windows(&ferroehr::access_log::seal::ACCESS_LOG, false)
        .await
        .expect("the verifier");
    assert!(findings.is_empty(), "the windows verify: {findings:?}");
    let verification = log.verify(None).await.expect("verify the checkpoints");
    assert!(verification.intact(), "{verification:?}");
    let signed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit.access_log_seal WHERE proof IS NOT NULL")
            .fetch_one(&pool)
            .await
            .expect("the seals");
    assert_eq!(
        usize::try_from(signed).expect("a count"),
        windows.len(),
        "every window is signed"
    );
}

/// The log is append-only: the runtime refuses an update, a delete and a
/// truncate of an entry, and of a system record.
#[tokio::test]
async fn the_log_refuses_every_change_but_the_tombstone() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    write(&pool, std::iter::once(1)).await;
    let outside = ferroehr::system_log::store::AuditRecord {
        event: ferroehr::system_log::event::AuditEvent::new(
            ferroehr::system_log::event::EventActionCode::Execute,
            ferroehr::system_log::event::ObjectClass::Authentication,
            ferroehr::system_log::event::EventOutcome::Success,
        ),
        subject: None,
        entry: None,
    };
    ferroehr::system_log::store::AuditStore::new(pool.clone())
        .write(vec![outside], &[])
        .await
        .expect("a system record");
    for statement in [
        "UPDATE audit.access_log_entry SET content = '{}'",
        "DELETE FROM audit.access_log_entry",
        "TRUNCATE audit.access_log_entry",
        "UPDATE audit.audit_event SET principal = 'nobody'",
        "DELETE FROM audit.audit_event",
        "TRUNCATE audit.audit_event",
    ] {
        let refused = sqlx::query(statement)
            .execute(&pool)
            .await
            .expect_err(statement);
        assert!(
            refused.to_string().contains("append-only"),
            "{statement}: {refused}"
        );
    }
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_entry")
        .fetch_one(&pool)
        .await
        .expect("the log");
    assert_eq!(left, 1, "the entry is kept");
}

/// A seal that does not follow the seal state is refused by nothing but
/// found by the verifier: a seal row written past the sealer reads as a
/// removed or changed seal.
#[tokio::test]
async fn a_seal_written_past_the_sealer_is_found() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let log = checkpoints(&pool, SYSTEM, keyring(&generate_key()));
    write(&pool, 0..3).await;
    log.store()
        .seal_committed(&ferroehr::access_log::seal::ACCESS_LOG)
        .await
        .expect("sealed");
    sqlx::query(
        "INSERT INTO audit.access_log_seal (window_no, first_id, last_id, entries, \
         previous_digest, digest, sealed_at) \
         SELECT window_no + 1, last_id + 1, last_id + 5, 0, digest, digest, now() \
         FROM audit.access_log_seal ORDER BY window_no DESC LIMIT 1",
    )
    .execute(&pool)
    .await
    .expect("a seal past the sealer");
    let findings = log
        .store()
        .verify_windows(&ferroehr::access_log::seal::ACCESS_LOG, false)
        .await
        .expect("the verifier");
    assert!(!findings.is_empty(), "the stray seal is found");
}

/// An entry the intake writes with every column of its index row reads back
/// as the canonical text it was written as, byte for byte, from the one text
/// array, the outcome array and the policy array the statement takes (#6862).
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn an_entry_reads_back_as_the_text_it_was_written_as() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let policy: Vec<u8> =
        sqlx::query_scalar("SELECT audit.register_render_policy('{\"intake\": true}'::jsonb)")
            .fetch_one(&pool)
            .await
            .expect("the render policy");
    let mut written = entry(1, SYSTEM, EHR);
    let index = IndexRow {
        action: "R",
        outcome: 4,
        principal: Some("dr-intake".to_owned()),
        patient_id: Some("patient-intake".to_owned()),
        resource_id: Some("0193f1a2-7c1e-7b4a-9f00-0000000000aa".to_owned()),
        request_id: Some("request-intake".to_owned()),
        client_ip: Some("192.0.2.7".to_owned()),
        ehr_id: Some(EHR.to_owned()),
        render_policy: policy,
    };
    let intake = IntakeEntry::of(&mut written, Some(index)).expect("a stored form");
    let mut conn = pool.acquire().await.expect("a connection");
    take_in(
        &mut conn,
        &[intake],
        None,
        &BTreeSet::new(),
        &ferroehr::access_log::intake::tokens::KnownTokens::default(),
        ferroehr::system_log::config::ReadDurability::BeforeAnswer,
    )
    .await
    .expect("the intake write");
    let uid = "0193f1a2-7c1e-7b4a-9f00-000000000001";
    let read = AccessLogStore::new(pool.clone())
        .read(uid)
        .await
        .expect("the store reads")
        .expect("the entry is stored");
    let AccessLogRecord::AccessLogEntry(read) = read else {
        panic!("the stored record is an entry");
    };
    assert_eq!(
        canonical_form(&read).expect("the read entry's canonical form"),
        canonical_form(&written).expect("the written entry's canonical form"),
        "the stored entry reads back byte for byte"
    );
}
