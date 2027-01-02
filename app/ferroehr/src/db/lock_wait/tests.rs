// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A migration beside a transaction that holds its table, against a real
//! `PostgreSQL`. Each case waits for a state it reads, never for a time.

use std::sync::{Arc, Mutex};

use sqlx::migrate::MigrationType;
use sqlx::{PgPool, SqlSafeStr as _};
use tokio::task::LocalSet;

use super::*;
use crate::db::domain::Domain;
use crate::db::preparation_turn::PREPARATION_LOCK;
use crate::db::{CLINICAL_MIGRATOR, EXT_MIGRATOR, domain_migrator, run_migrations};

/// A store that lacks `clinical/0032`, which adds a column to `clinical.ehr`.
async fn behind() -> (testkit::TestDb, PgPool) {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    for statement in [
        "ALTER TABLE clinical.ehr DROP COLUMN hidden_at",
        "DELETE FROM clinical._sqlx_migrations WHERE version = 32",
    ] {
        sqlx::query(statement)
            .execute(&pool)
            .await
            .expect("the store goes back");
    }
    (db, pool)
}

/// A session of its own beside the pool.
async fn session(pool: &PgPool) -> PgConnection {
    PgConnection::connect_with(&pool.connect_options())
        .await
        .expect("a connection")
}

/// A transaction that has read `table` and stays open, as a report or a dump
/// does.
async fn reader_of(pool: &PgPool, table: &str) -> PgConnection {
    let mut conn = session(pool).await;
    for statement in [
        "SET application_name = 'yearly-report'".to_owned(),
        "BEGIN".to_owned(),
        format!("SELECT count(*) FROM {table}"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut conn)
            .await
            .expect("the read takes its lock");
    }
    conn
}

/// A [`reader_of`] `clinical.ehr`.
async fn reader(pool: &PgPool) -> PgConnection {
    reader_of(pool, "clinical.ehr").await
}

/// Ends the transaction of a [`reader_of`].
async fn ends(mut held: PgConnection) {
    sqlx::query("ROLLBACK")
        .execute(&mut held)
        .await
        .expect("the report ends");
}

/// Whether the store has `clinical/0032`: its line and its column.
async fn applied(pool: &PgPool) -> (bool, bool) {
    sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM clinical._sqlx_migrations WHERE version = 32), \
                EXISTS (SELECT 1 FROM pg_attribute WHERE attrelid = 'clinical.ehr'::regclass \
                        AND attname = 'hidden_at' AND NOT attisdropped)",
    )
    .fetch_one(pool)
    .await
    .expect("the ledger and the table")
}

/// Whether a session of this database waits for the lock `kind`.
async fn waits_for(pool: &PgPool, kind: &str) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_locks l JOIN pg_database d ON d.oid = l.database \
                        WHERE d.datname = current_database() AND NOT l.granted \
                          AND l.locktype = $1)",
    )
    .bind(kind)
    .fetch_one(pool)
    .await
    .expect("the locks")
}

/// Runs the clinical set once over a connection of its own, opened with
/// `options`, and answers the `lock_timeout` the session has afterwards too.
async fn once(options: PgConnectOptions, attempt: Duration) -> (Result<(), DbError>, String) {
    once_in(Domain::Clinical, options, attempt).await
}

/// As [`once`], over the set of `domain`.
async fn once_in(
    domain: Domain,
    options: PgConnectOptions,
    attempt: Duration,
) -> (Result<(), DbError>, String) {
    let (schema, migrator) = domain_migrator(domain);
    let mut conn = PgConnection::connect_with(&options)
        .await
        .expect("a connection");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SET search_path TO {schema}, ext"
    )))
    .execute(&mut conn)
    .await
    .expect("the search path");
    let waits = LockWaits {
        attempt,
        patience: Duration::ZERO,
        ..LockWaits::default()
    };
    let outcome = run_set(&mut conn, &options, schema, migrator, waits).await;
    let setting = sqlx::query_scalar("SHOW lock_timeout")
        .fetch_one(&mut conn)
        .await
        .expect("the setting");
    (outcome, setting)
}

/// While a transaction holds the table, others read and write it between the
/// attempts, and the migration is applied once that transaction ends. The
/// statement timeout ends a read that would queue for as long as it is open.
#[tokio::test]
async fn reads_and_writes_pass_a_migration_that_waits() {
    let (_db, pool) = behind().await;
    let held = reader(&pool).await;
    let beside = LocalSet::new();
    let migrating = beside.spawn_local({
        let pool = pool.clone();
        async move { run_migrations(&pool).await }
    });
    let serving = async {
        while !waits_for(&pool, "relation").await {
            assert!(!migrating.is_finished(), "the migration waits");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let mut serving = session(&pool).await;
        sqlx::query("SET statement_timeout = '60s'")
            .execute(&mut serving)
            .await
            .expect("the bound");
        for statement in [
            "SELECT count(*) FROM clinical.ehr",
            "UPDATE clinical.ehr SET archived_at = NULL WHERE archived_at IS NOT NULL",
        ] {
            sqlx::query(statement)
                .execute(&mut serving)
                .await
                .expect("the server that runs goes on");
        }
        assert_eq!(applied(&pool).await, (false, false));

        ends(held).await;
        migrating
            .await
            .expect("the task ends")
            .expect("the migration is applied");
    };
    beside.run_until(serving).await;
    assert_eq!(applied(&pool).await, (true, true));
}

/// A migration that gives up names itself, leaves nothing behind, and applies
/// at the next start.
#[tokio::test]
async fn a_migration_that_gives_up_leaves_nothing() {
    let (_db, pool) = behind().await;
    let held = reader(&pool).await;
    let options = PgConnectOptions::clone(&pool.connect_options());
    let (outcome, _) = once(options.clone(), Duration::from_millis(50)).await;
    let error = outcome.expect_err("the table is held");
    assert!(
        matches!(&error, DbError::MigrationBlocked { migration, .. } if migration == "clinical/0032"),
        "{error}"
    );
    assert_eq!(applied(&pool).await, (false, false));

    ends(held).await;
    let (outcome, setting) = once(options, Duration::from_millis(50)).await;
    outcome.expect("the next start applies it");
    assert_eq!(applied(&pool).await, (true, true));
    assert_eq!(setting, "0", "the bound ends with the set");
}

/// The operator's own `lock_timeout` is the one an attempt waits: the hour the
/// migrator would take is not waited.
#[tokio::test]
async fn the_lock_timeout_of_the_operator_stays() {
    let (_db, pool) = behind().await;
    let held = reader(&pool).await;
    let options =
        PgConnectOptions::clone(&pool.connect_options()).options([("lock_timeout", "40ms")]);
    let (outcome, setting) = once(options, Duration::from_hours(1)).await;
    assert!(
        matches!(outcome, Err(DbError::MigrationBlocked { .. })),
        "{outcome:?}"
    );
    assert_eq!(setting, "40ms");
    ends(held).await;
}

/// The operator reads the table, the application and the age of the
/// transaction, and nothing of what it runs.
#[tokio::test]
async fn whom_a_migration_waits_for_is_named() {
    let (_db, pool) = behind().await;
    let mut held = reader(&pool).await;
    let holder: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut held)
        .await
        .expect("the reader's pid");
    let mut waiter = session(&pool).await;
    let waiting: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut waiter)
        .await
        .expect("the waiter's pid");
    let locking = tokio::spawn(async move {
        sqlx::query("ALTER TABLE clinical.ehr ADD COLUMN hidden_at timestamptz")
            .execute(&mut waiter)
            .await
    });
    let mut conn = session(&pool).await;
    let blocker = loop {
        if let Some(blocker) = blocker_of(&mut conn, waiting).await.expect("the locks") {
            break blocker;
        }
        assert!(!locking.is_finished(), "the statement waits");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(blocker.relation.as_deref(), Some("clinical.ehr"));
    assert_eq!(blocker.pid, holder);
    assert_eq!(blocker.application.as_deref(), Some("yearly-report"));
    assert!(blocker.open_seconds.is_some());
    let told = Waited(Some(Box::new(blocker))).to_string();
    assert!(told.contains("`clinical.ehr`") && told.contains("`yearly-report`"));
    assert!(!told.to_lowercase().contains("select"), "{told}");
    ends(held).await;
    locking
        .await
        .expect("the task ends")
        .expect("the lock is given");
}

/// A replica waits for the one that prepares, past a `lock_timeout` the
/// operator set, and holds no snapshot meanwhile: a concurrent index build of
/// the other one would wait for it.
#[tokio::test]
async fn a_replica_outwaits_the_lock_timeout_behind_another() {
    let (_db, pool) = behind().await;
    let mut other = session(&pool).await;
    sqlx::query(PREPARATION_LOCK)
        .execute(&mut other)
        .await
        .expect("another replica prepares");
    let holder: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut other)
        .await
        .expect("the other replica's pid");
    let bounded = PgPool::connect_with(
        PgConnectOptions::clone(&pool.connect_options()).options([("lock_timeout", "20ms")]),
    )
    .await
    .expect("a pool");
    let beside = LocalSet::new();
    let replica = beside.spawn_local(async move { run_migrations(&bounded).await });
    let preparing = async {
        loop {
            let outwaited: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
                            WHERE datname = current_database() AND pid <> $1 \
                              AND query = $2 AND state = 'idle' AND backend_xmin IS NULL \
                              AND clock_timestamp() - backend_start > interval '200 ms')",
            )
            .bind(holder)
            .bind(PREPARATION_LOCK)
            .fetch_one(&pool)
            .await
            .expect("the locks");
            if outwaited {
                break;
            }
            assert!(!replica.is_finished(), "the replica waits");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(applied(&pool).await, (false, false));
        other.close().await.expect("the other replica is done");
        replica
            .await
            .expect("the task ends")
            .expect("the replica prepares next");
    };
    beside.run_until(preparing).await;
    assert_eq!(applied(&pool).await, (true, true));
}

/// A refused file is run again from its start, which is safe because each is
/// one transaction, or one concurrent build whose rest is dropped first.
#[test]
fn every_migration_is_one_transaction_or_one_concurrent_build() {
    let sets = std::iter::once(&EXT_MIGRATOR)
        .chain(Domain::ALL.iter().map(|domain| domain_migrator(*domain).1));
    for migration in sets.flat_map(|set| set.iter()).filter(|file| file.no_tx) {
        let statement: Vec<&str> = migration
            .sql
            .as_str()
            .lines()
            .filter(|line| !line.starts_with("--") && !line.is_empty())
            .collect();
        let statement = statement.join("\n");
        assert!(
            statement.starts_with("CREATE INDEX CONCURRENTLY IF NOT EXISTS ")
                && statement.find(';') == Some(statement.len() - 1),
            "{:04} runs outside a transaction, so a refused lock leaves half of it",
            migration.version
        );
    }
}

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

/// The pause grows and has an end.
#[test]
fn the_pause_grows_to_fifteen_seconds() {
    let pauses: Vec<u64> = [1, 2, 7, 8, u32::MAX]
        .map(|refusals| pause(refusals).as_secs())
        .into();
    assert_eq!(pauses, [2, 4, 14, 15, 15]);
}

/// A set of files of a case's own, numbered from 1, and a connection whose
/// search path leads to a schema for its bookkeeping.
async fn set_of(pool: &PgPool, files: &[&'static str]) -> (PgConnection, Migrator) {
    let mut conn = session(pool).await;
    for statement in [
        "CREATE SCHEMA waits",
        "SET search_path TO waits",
        "CREATE SEQUENCE tries",
        "CREATE SEQUENCE more_tries",
    ] {
        sqlx::query(statement)
            .execute(&mut conn)
            .await
            .expect("the schema of the case");
    }
    let files = (1..)
        .zip(files)
        .map(|(version, sql)| {
            Migration::new(
                version,
                "case".into(),
                MigrationType::Simple,
                (*sql).into_sql_str(),
                false,
            )
        })
        .collect();
    (conn, Migrator::with_migrations(files))
}

/// The second file has five minutes of its own: its first refusal comes after
/// the patience since the first refusal of the file before it has run out.
#[tokio::test]
async fn each_file_has_a_patience_of_its_own() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    // A sequence keeps its count through a rollback, so each file is refused exactly once.
    let (mut conn, set) = set_of(
        &pool,
        &[
            "DO $$ BEGIN IF nextval('tries') = 1 THEN RAISE lock_not_available; END IF; END $$",
            "DO $$ BEGIN IF nextval('more_tries') = 1 THEN RAISE lock_not_available; END IF; END $$",
        ],
    )
    .await;
    let waits = LockWaits {
        patience: Duration::from_secs(1),
        ..LockWaits::default()
    };
    assert!(pause(1) > waits.patience, "the pause outlasts the patience");
    let options = PgConnectOptions::clone(&pool.connect_options());
    run_set(&mut conn, &options, "waits", &set, waits)
        .await
        .expect("each file is refused once and applied");
}

/// While the transaction in its way is open a file is not tried again, so what
/// it did before it asked for the lock is not done again either, and the error
/// names that transaction.
#[tokio::test]
async fn a_file_is_not_tried_again_while_the_transaction_is_open() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let held = reader(&pool).await;
    let (mut conn, set) = set_of(
        &pool,
        &["SELECT nextval('tries'); LOCK TABLE clinical.ehr IN ACCESS EXCLUSIVE MODE"],
    )
    .await;
    let waits = LockWaits {
        attempt: Duration::from_secs(5),
        patience: Duration::from_secs(3),
        ..LockWaits::default()
    };
    let options = PgConnectOptions::clone(&pool.connect_options());
    let error = run_set(&mut conn, &options, "waits", &set, waits)
        .await
        .expect_err("the table is held");
    let told = error.to_string();
    assert!(
        told.contains("`waits/0001`")
            && told.contains("`clinical.ehr`")
            && told.contains("`yearly-report`"),
        "{told}"
    );
    let tries: i64 = sqlx::query_scalar("SELECT last_value FROM waits.tries")
        .fetch_one(&pool)
        .await
        .expect("the count");
    assert_eq!(tries, 1);
    ends(held).await;
}

/// `0033` catches the refusal of its lock and asks again without an end. The
/// migrator ends it, and the audits it held are read again.
#[tokio::test]
async fn a_file_that_asks_again_itself_has_a_bound() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    sqlx::query("DELETE FROM clinical._sqlx_migrations WHERE version = 33")
        .execute(&pool)
        .await
        .expect("the store goes back");
    let held = reader_of(&pool, "clinical.version").await;
    let options = PgConnectOptions::clone(&pool.connect_options());
    let (outcome, _) = once(options, Duration::from_millis(500)).await;
    let error = outcome.expect_err("the versions are held");
    assert!(
        matches!(&error, DbError::MigrationBlocked { migration, .. } if migration == "clinical/0033"),
        "{error}"
    );
    sqlx::query(
        "DO $$ BEGIN LOCK TABLE clinical.commit_audit_facts IN ROW EXCLUSIVE MODE NOWAIT; END $$",
    )
    .execute(&pool)
    .await
    .expect("a commit has its lock");
    ends(held).await;
}

/// The files that catch the refusal of their lock are known, and no other one
/// loses its freedom to run for as long as it takes.
#[test]
fn two_files_ask_again_themselves() {
    let mut asking: Vec<(&str, i64)> = Domain::ALL
        .iter()
        .map(|domain| domain_migrator(*domain))
        .chain([("ext", &EXT_MIGRATOR)])
        .flat_map(|(schema, set)| {
            set.iter()
                .filter(|migration| catches_its_refusal(migration))
                .map(move |migration| (schema, migration.version))
        })
        .collect();
    asking.sort_unstable();
    assert_eq!(asking, [("clinical", 33), ("party", 33)]);
}

/// What a case's subscriber wrote.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("the log").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A file that holds its locks says so while it runs: its name, the tables no
/// one reads and those no one writes.
#[tokio::test]
async fn a_file_that_runs_says_who_waits_for_it() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let mut work = session(&pool).await;
    sqlx::query("SELECT pg_advisory_lock(8652)")
        .execute(&mut work)
        .await
        .expect("the file has work to do");
    let (mut conn, set) = set_of(
        &pool,
        &["LOCK TABLE clinical.ehr IN ACCESS EXCLUSIVE MODE; \
           LOCK TABLE clinical.template_ref IN SHARE MODE; \
           SELECT pg_advisory_xact_lock(8652)"],
    )
    .await;
    let log = Log::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer({
            let log = log.clone();
            move || log.clone()
        })
        .finish();
    let _subscribed = tracing::subscriber::set_default(subscriber);
    let waits = LockWaits {
        attempt: Duration::from_hours(1),
        tell: Duration::ZERO,
        ..LockWaits::default()
    };
    let options = PgConnectOptions::clone(&pool.connect_options());
    let beside = LocalSet::new();
    let migrating =
        beside.spawn_local(async move { run_set(&mut conn, &options, "waits", &set, waits).await });
    let reading = async {
        loop {
            let told = String::from_utf8(log.0.lock().expect("the log").clone()).expect("text");
            if told.contains(
                "goes on: reads and writes of clinical.ehr wait, and writes of \
                 clinical.template_ref wait while its reads go on",
            ) {
                assert!(told.contains("waits/0001"), "{told}");
                break;
            }
            assert!(!migrating.is_finished(), "the file runs");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        work.close().await.expect("the work is done");
        migrating
            .await
            .expect("the task ends")
            .expect("the file is applied");
    };
    beside.run_until(reading).await;
}
