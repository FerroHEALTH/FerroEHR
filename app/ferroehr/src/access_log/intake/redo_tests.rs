// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entries answered before their flush are kept until flushed, and a
//! server crash takes none of them for good (#7674).

use std::time::Duration;

use super::Exposure;
use crate::access_log::intake::GroupWriter;
use crate::access_log::intake::gathering::Gathering;
use crate::access_log::intake::tests::intake;
use crate::system_log::config::ReadDurability;

/// The EHR id of the `n`th drill read.
fn uid(n: usize) -> String {
    format!("7d44b88c-4199-4bad-97dc-{n:012x}")
}

/// The kept batches leave in order as the flush confirms them, a redo takes
/// them all, and a failed redo keeps them again before the newer ones.
#[test]
fn kept_entries_leave_as_they_are_confirmed() {
    let exposure = Exposure::default();
    exposure.expose(vec![intake(&uid(1)), intake(&uid(2))]);
    exposure.expose(vec![intake(&uid(3))]);
    assert_eq!(exposure.newest(), Some(2));
    exposure.confirm(1);
    assert_eq!(exposure.held().entries, 1);
    let taken = exposure.take();
    assert_eq!(taken.len(), 1);
    assert!(exposure.newest().is_none());
    exposure.expose(vec![intake(&uid(4))]);
    exposure.restore(taken);
    assert_eq!(exposure.held().entries, 2);
    assert!(exposure.room(super::REDO_MAX - 2));
    assert!(!exposure.room(super::REDO_MAX - 1));
}

/// How many of the EHRs `ehrs` an entry in the log names; `None` while the
/// server does not answer.
async fn present(pool: &sqlx::PgPool, ehrs: &[String]) -> Option<usize> {
    let present: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_log_entry e WHERE e.ehr_id = ANY($1::uuid[])",
    )
    .bind(ehrs)
    .fetch_one(pool)
    .await
    .ok()?;
    usize::try_from(present).ok()
}

/// The server's boot token; `None` while it holds none or does not answer.
async fn token(pool: &sqlx::PgPool) -> Option<uuid::Uuid> {
    sqlx::query_scalar("SELECT (SELECT b.token FROM audit.access_log_boot b)")
        .fetch_one(pool)
        .await
        .ok()
        .flatten()
}

/// The crash drill: reads answered before their flush, then a server
/// process killed, which makes `PostgreSQL` drop its shared memory and
/// recover from the WAL as after a crash (docs §28.4: an immediate shutdown
/// is equivalent). Every answered entry is in the log afterwards, the boot
/// token changed, and the writer's row leaves when it retires.
#[tokio::test]
async fn a_server_crash_takes_no_answered_entry() {
    let db = testkit::isolated::db().await.expect("isolated database");
    let pool = db.pool();
    let writer = GroupWriter::spawn_gathering(
        &pool,
        Gathering {
            window: Duration::ZERO,
            writers: 2,
            durability: ReadDurability::AfterAnswer,
        },
    );
    let mut answered = Vec::new();
    for n in 0..400 {
        let ehr = uid(0x1000 + n);
        writer
            .write(vec![intake(&ehr)])
            .await
            .expect("an answered read");
        answered.push(ehr);
    }
    let mut before = None;
    for _ in 0..40 {
        before = token(&pool).await;
        if before.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let before = before.expect("the watch reads the boot token");
    let victim: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&pool)
        .await
        .expect("a backend");
    // NOTE: PostgreSQL docs "COPY", TO PROGRAM runs as the server's user; the killed backend
    // makes the postmaster reinitialise and recover, which also ends this statement.
    let killed = sqlx::query(sqlx::AssertSqlSafe(format!(
        "COPY (SELECT 1) TO PROGRAM 'kill -9 {victim}'"
    )))
    .execute(&pool)
    .await;
    drop(killed);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let after = token(&pool).await;
        let held = present(&pool, &answered).await;
        if after.is_some_and(|after| after != before) && held == Some(answered.len()) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "after the crash the log holds {held:?} of {} answered entries, boot token {after:?}",
            answered.len()
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    writer.retire().await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_durability")
        .fetch_one(&pool)
        .await
        .expect("the rows read");
    assert_eq!(rows, 0, "a retired writer leaves no row");
}
