// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statement budget of a SCIM Group member change (#7253): the round
//! trips a PATCH that adds 20 members (RFC 7644 §3.5.2.1) and one that
//! removes them all (§3.5.2.2, `remove` with the `path` `members` and no
//! filter) send, and the statements `PostgreSQL` runs nested in them, read
//! from `pg_stat_statements` for the test's own database. Each membership is
//! a `PARTY_RELATIONSHIP` of its own (#7192), so both grow with the members.
//! No specification governs the cost of a request: our own design.

use serde_json::json;
use sqlx::PgPool;

use super::groups::{group, patch, user};
use super::{CLIENT, app_auditing};
use http::StatusCode;

/// The members each measured PATCH adds or removes.
const MEMBERS: u32 = 20;

/// The most round trips and nested statements a PATCH adding [`MEMBERS`]
/// members takes: the measured figures, which only ever come down.
const ADD: (i64, i64) = (247, 80);

/// The most round trips and nested statements a PATCH removing [`MEMBERS`]
/// members takes: the measured figures, which only ever come down.
const REMOVE: (i64, i64) = (326, 80);

/// The round trips and the nested statements the test's database ran since
/// its count began, leaving out the count's own reads of the statement table.
async fn counted(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as(
        "SELECT coalesce(sum(calls) FILTER (WHERE toplevel), 0)::bigint, \
                coalesce(sum(calls) FILTER (WHERE NOT toplevel), 0)::bigint \
         FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
           AND query NOT LIKE '%pg_stat_statements%'",
    )
    .fetch_one(pool)
    .await
    .expect("pg_stat_statements reads")
}

/// The round trips and nested statements of the PATCH `operations` of the
/// Group `id`, counted alone.
async fn measured(
    app: &axum::Router,
    pool: &PgPool,
    id: &str,
    operations: serde_json::Value,
) -> (i64, i64) {
    let evicted = testkit::statements::statement_window(pool)
        .await
        .expect("the statement counts reset");
    assert_eq!(
        patch(app, CLIENT, id, operations).await.0,
        StatusCode::NO_CONTENT
    );
    let counts = counted(pool).await;
    testkit::statements::assert_statements_kept(pool, evicted)
        .await
        .expect("no statement evicted while the test counted them");
    counts
}

/// A PATCH that adds 20 members and one that removes them all stay within
/// their budgets, measured after a warm-up add and remove on another Group.
#[tokio::test]
async fn a_group_member_change_stays_within_its_statement_budget() {
    let (_db, pool, app) = app_auditing(false).await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it (shared_preload_libraries)");
    let mut ids = Vec::new();
    for n in 1..=MEMBERS {
        ids.push(user(&app, CLIENT, n).await);
    }
    let add = json!([{ "op": "add", "path": "members",
                       "value": ids.iter().map(|id| json!({ "value": id })).collect::<Vec<_>>() }]);
    let remove = json!([{ "op": "remove", "path": "members" }]);
    let (warm, _) = group(&app, CLIENT, "Warm-up", &[]).await;
    for operations in [&add, &remove] {
        assert_eq!(
            patch(&app, CLIENT, &warm, operations.clone()).await.0,
            StatusCode::NO_CONTENT
        );
    }

    let (id, _) = group(&app, CLIENT, "Measured", &[]).await;
    let added = measured(&app, &pool, &id, add).await;
    let removed = measured(&app, &pool, &id, remove).await;

    let report = format!(
        "add: {} round trips (<= {}), {} nested (<= {}); remove: {} round trips (<= {}), {} \
         nested (<= {})",
        added.0, ADD.0, added.1, ADD.1, removed.0, REMOVE.0, removed.1, REMOVE.1
    );
    assert!(
        added.0 <= ADD.0 && added.1 <= ADD.1 && removed.0 <= REMOVE.0 && removed.1 <= REMOVE.1,
        "a SCIM Group member change exceeds its budget: {report}"
    );
}
