// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The build of an index beside the commits: what cuts one off, what is left of
//! it, and how the next start goes on.

use std::time::Duration;

use sqlx::postgres::PgConnectOptions;
use sqlx::{PgConnection, PgPool};
use tokio::task::LocalSet;

use super::super::{LockWaits, built_index};
use super::{ends, once, once_in, session};
use crate::db::domain::Domain;
use crate::db::preparation_turn::PREPARATION_LOCK;
use crate::db::{CLINICAL_MIGRATOR, DbError, run_migrations};

/// A store that lacks `clinical/0043`, the build of an index beside the commits,
/// and a commit under way that wrote node rows.
async fn before_the_build() -> (testkit::TestDb, PgPool, PgConnection) {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let commit = without(&pool, "clinical", 43, "idx_node_hot_value_time", "node_hot").await;
    (db, pool, commit)
}

/// Takes the file `version` of `schema` back, which builds `index` on `table`, and begins
/// a commit that wrote the table.
async fn without(
    pool: &PgPool,
    schema: &str,
    version: i64,
    index: &str,
    table: &str,
) -> PgConnection {
    for statement in [
        format!("DROP INDEX {schema}.{index}"),
        format!("DELETE FROM {schema}._sqlx_migrations WHERE version = {version}"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(pool)
            .await
            .expect("the store goes back");
    }
    commit_under_way(pool, &format!("{schema}.{table}")).await
}

/// A transaction that wrote `table` and has not ended.
async fn commit_under_way(pool: &PgPool, table: &str) -> PgConnection {
    let mut commit = session(pool).await;
    for statement in [
        "BEGIN".to_owned(),
        format!("LOCK TABLE {table} IN ROW EXCLUSIVE MODE"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut commit)
            .await
            .expect("the commit begins");
    }
    commit
}

/// Whether the index of `clinical/0043` is valid; `None` without an index.
async fn built(pool: &PgPool) -> Option<bool> {
    valid(pool, "clinical.idx_node_hot_value_time").await
}

/// Whether the index `name` is valid; `None` without an index.
async fn valid(pool: &PgPool, name: &str) -> Option<bool> {
    sqlx::query_scalar("SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass($1)")
        .bind(name)
        .fetch_optional(pool)
        .await
        .expect("the catalog")
}

/// A build that gives up leaves an index no statement uses, and the next start
/// drops it and builds it whole.
#[tokio::test]
async fn a_build_that_was_cut_off_is_built_again() {
    let (_db, pool, commit) = before_the_build().await;
    let options = PgConnectOptions::clone(&pool.connect_options());
    let bounded = options.clone().options([("lock_timeout", "40ms")]);
    let (outcome, _) = once(bounded, Duration::from_hours(1)).await;
    let error = outcome.expect_err("a commit is under way");
    assert!(
        matches!(&error, DbError::MigrationBlocked { migration, .. } if migration == "clinical/0043"),
        "{error}"
    );
    assert_eq!(built(&pool).await, Some(false));

    ends(commit).await;
    run_migrations(&pool)
        .await
        .expect("the next start builds it");
    assert_eq!(built(&pool).await, Some(true));
}

/// So are the indexes the erasure of a party reads by, the two over a function among them
/// (#8785).
#[tokio::test]
async fn each_build_for_the_erasure_of_a_party_is_built_again() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    for (version, index, table) in [
        (58, "idx_version_cold_contribution", "version_cold"),
        (59, "idx_version_cold_commit_audit", "version_cold"),
        (
            60,
            "idx_vo_attestation_cold_contribution",
            "vo_attestation_cold",
        ),
        (62, "idx_version_hot_ids_named", "version_hot"),
        (63, "idx_version_cold_ids_named", "version_cold"),
    ] {
        let name = format!("party.{index}");
        let commit = without(&pool, "party", version, index, table).await;
        let options = PgConnectOptions::clone(&pool.connect_options());
        let bounded = options.options([("lock_timeout", "40ms")]);
        let (outcome, _) = once_in(Domain::Party, bounded, Duration::from_hours(1)).await;
        outcome.expect_err("a commit is under way");
        assert_eq!(valid(&pool, &name).await, Some(false), "{name}");

        ends(commit).await;
        run_migrations(&pool)
            .await
            .expect("the next start builds it");
        assert_eq!(valid(&pool, &name).await, Some(true), "{name}");
    }
}

/// Two replicas start together: the one that waits for its turn does not stand
/// in the way of the build of the other.
#[tokio::test]
async fn a_replica_that_waits_does_not_stop_a_build() {
    let (_db, pool, commit) = before_the_build().await;
    let beside = LocalSet::new();
    let start = |pool: PgPool| beside.spawn_local(async move { run_migrations(&pool).await });
    let first = start(pool.clone());
    let starting = async {
        testkit::lock_waits::queued(&pool, 1)
            .await
            .expect("the build waits for the commit");
        let second = start(pool.clone());
        loop {
            let asks: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
                                WHERE datname = current_database() AND query = $1)",
            )
            .bind(PREPARATION_LOCK)
            .fetch_one(&pool)
            .await
            .expect("the sessions");
            if asks {
                break;
            }
            assert!(!second.is_finished(), "the second replica waits");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        ends(commit).await;
        for replica in [first, second] {
            replica
                .await
                .expect("the task ends")
                .expect("the replica starts");
        }
    };
    beside.run_until(starting).await;
    assert_eq!(built(&pool).await, Some(true));
}

/// The build drops what is left of its own index and of no other one: the comment of
/// `clinical/0043` names an index that an operator may be about to drop.
#[tokio::test]
async fn an_index_the_comment_names_is_left_alone() {
    const NAMED: &str = "clinical.idx_node_hot_value_search";
    let (_db, pool, commit) = before_the_build().await;
    ends(commit).await;
    let file = CLINICAL_MIGRATOR
        .iter()
        .find(|file| file.version == 43)
        .expect("clinical/0043");
    assert_eq!(
        built_index(file.sql.as_str()),
        Some("idx_node_hot_value_time")
    );
    assert!(file.sql.as_str().contains("idx_node_hot_value_search"));

    let mut operator = session(&pool).await;
    sqlx::query("DROP INDEX clinical.idx_node_hot_value_search")
        .execute(&mut operator)
        .await
        .expect("the index goes");
    let commit = commit_under_way(&pool, "clinical.node_hot").await;
    sqlx::query("SET lock_timeout = '40ms'")
        .execute(&mut operator)
        .await
        .expect("the bound");
    sqlx::query(
        "CREATE INDEX CONCURRENTLY idx_node_hot_value_search ON clinical.node_hot (value_text)",
    )
    .execute(&mut operator)
    .await
    .expect_err("a commit is under way");
    ends(commit).await;
    assert_eq!(valid(&pool, NAMED).await, Some(false));

    run_migrations(&pool).await.expect("the build runs");
    assert_eq!(built(&pool).await, Some(true));
    assert_eq!(valid(&pool, NAMED).await, Some(false));
}

/// A replica of v6.0.0-rc20 waits for its turn inside the lock function and holds a
/// snapshot, so a build under way ends in a deadlock. It is tried again, and succeeds
/// once that replica is stopped.
#[tokio::test]
async fn a_build_outlives_a_replica_of_the_last_candidate() {
    let (_db, pool, commit) = before_the_build().await;
    let beside = LocalSet::new();
    let build = beside.spawn_local({
        let pool = pool.clone();
        async move { run_migrations(&pool).await }
    });
    let starting = async {
        testkit::lock_waits::queued(&pool, 1)
            .await
            .expect("the build waits for the commit");
        let mut earlier = session(&pool).await;
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut earlier)
            .await
            .expect("the replica's pid");
        // The build is the one that looks for the deadlock.
        sqlx::query("SET deadlock_timeout = '1h'")
            .execute(&mut earlier)
            .await
            .expect("the setting");
        let earlier = tokio::spawn(async move {
            sqlx::query("SELECT pg_advisory_lock(hashtext('ferroehr:schema-preparation'))")
                .execute(&mut earlier)
                .await
        });
        testkit::lock_waits::queued(&pool, 2)
            .await
            .expect("the replica waits for its turn");
        ends(commit).await;
        loop {
            // The migrator holds the lock and runs nothing: it was refused and pauses.
            let refused: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_locks l \
                            JOIN pg_stat_activity a ON a.pid = l.pid \
                            WHERE a.datname = current_database() AND l.granted \
                              AND l.locktype = 'advisory' AND a.state = 'idle')",
            )
            .fetch_one(&pool)
            .await
            .expect("the sessions");
            if refused && built(&pool).await == Some(false) {
                break;
            }
            assert!(!build.is_finished(), "the build meets the replica");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        sqlx::query("SELECT pg_terminate_backend($1)")
            .bind(pid)
            .execute(&pool)
            .await
            .expect("the replica is stopped");
        earlier
            .await
            .expect("the task ends")
            .expect_err("the replica was stopped while it waited");
        build.await.expect("the task ends").expect("the build runs");
    };
    beside.run_until(starting).await;
    assert_eq!(built(&pool).await, Some(true));
}

/// A build gives up when it waited its patience for a transaction, and not when a
/// deadlock ends it, however long it had built by then.
#[test]
fn the_time_a_build_takes_is_no_wait() {
    let waits = LockWaits::default();
    let (timeout, deadlock) = (Some("55P03"), Some("40P01"));
    for (patient, state, since, spent) in [
        (true, timeout, Duration::ZERO, true),
        (true, deadlock, Duration::ZERO, false),
        (true, deadlock, waits.patience, true),
        (false, timeout, Duration::ZERO, false),
        (false, timeout, waits.patience, true),
        (false, deadlock, Duration::ZERO, false),
    ] {
        assert_eq!(
            waits.spent(patient, state, since),
            spent,
            "{patient} {state:?} {since:?}"
        );
    }
}
