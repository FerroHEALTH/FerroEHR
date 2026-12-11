// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The statement budget of a SCIM Group member change (#7253): the round
//! trips a PATCH that adds 20 members (RFC 7644 §3.5.2.1) and one that
//! removes them all (§3.5.2.2, `remove` with the `path` `members` and no
//! filter) send, and the statements `PostgreSQL` runs nested in them. The
//! round trips are the statements sqlx sends inside the request's span, so
//! the server's own rounds beside it, which run more often the longer the
//! request takes, are not counted; the nested statements are read from
//! `pg_stat_statements` for the test's own database. Each membership is a
//! `PARTY_RELATIONSHIP` of its own (#7192), so both grow with the members.
//! The nested figures are measured on `PostgreSQL` 19, which probes the
//! referenced index for a foreign key check; `PostgreSQL` 18 runs that check
//! as a nested query, which the budget adds for that server (#7505).
//! No specification governs the cost of a request: our own design.

use serde_json::json;
use sqlx::PgPool;
use tracing::Instrument as _;
use tracing_subscriber::layer::SubscriberExt as _;

use super::groups::{group, patch, user};
use super::{CLIENT, app_auditing};
use crate::statement_budget::{REQUEST_SPAN, RoundTrips};
use http::StatusCode;

/// The members each measured PATCH adds or removes.
const MEMBERS: u32 = 20;

/// The most round trips and nested statements a PATCH adding [`MEMBERS`]
/// members takes on `PostgreSQL` 19: the measured figures, which only ever
/// come down.
const ADD: (i64, i64) = (246, 80);

/// The most round trips and nested statements a PATCH removing [`MEMBERS`]
/// members takes on `PostgreSQL` 19: the measured figures, which only ever
/// come down.
const REMOVE: (i64, i64) = (305, 80);

/// The foreign key checks each measured PATCH runs: `fk_event_outbox_contribution`
/// on the one `event_outbox` row its contribution writes.
const FOREIGN_KEY_CHECKS: i64 = 1;

/// The first `server_version_num` that checks a foreign key without a nested
/// query.
// NOTE: PostgreSQL 19 release notes §E.1.3.1.2 (commit 2da86c1ef): 19 probes the unique index,
// where 18's RI_FKey_check runs `SELECT 1 … FOR KEY SHARE` through SPI, which
// `pg_stat_statements.track = all` counts as one nested statement per check.
const FOREIGN_KEY_FAST_PATH: i64 = 190_000;

/// The nested statements the server adds to a budget measured on
/// `PostgreSQL` 19: the foreign key checks a server without the fast path
/// runs as queries of their own.
async fn foreign_key_queries(pool: &PgPool) -> i64 {
    let version: i64 = sqlx::query_scalar("SELECT current_setting('server_version_num')::bigint")
        .fetch_one(pool)
        .await
        .expect("server_version_num reads");
    if version < FOREIGN_KEY_FAST_PATH {
        FOREIGN_KEY_CHECKS
    } else {
        0
    }
}

/// The statements `PostgreSQL` ran nested in the test's database's statements
/// since its count began.
async fn nested(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements \
         WHERE NOT toplevel \
           AND dbid = (SELECT oid FROM pg_database WHERE datname = current_database())",
    )
    .fetch_one(pool)
    .await
    .expect("pg_stat_statements reads")
}

/// The round trips and nested statements of the PATCH `operations` of the
/// Group `id`, counted alone.
async fn measured(
    (app, pool, round_trips): (&axum::Router, &PgPool, &RoundTrips),
    id: &str,
    operations: serde_json::Value,
) -> (i64, i64) {
    let evicted = testkit::statements::statement_window(pool)
        .await
        .expect("the statement counts reset");
    let before = round_trips.sent();
    let answered = patch(app, CLIENT, id, operations)
        .instrument(tracing::info_span!(REQUEST_SPAN))
        .await;
    assert_eq!(answered.0, StatusCode::NO_CONTENT);
    let sent = i64::try_from(round_trips.sent() - before).expect("a count");
    let nested = nested(pool).await;
    testkit::statements::assert_statements_kept(pool, evicted)
        .await
        .expect("no statement evicted while the test counted them");
    (sent, nested)
}

/// A PATCH that adds 20 members and one that removes them all stay within
/// their budgets, measured after a warm-up add and remove on another Group.
#[tokio::test]
async fn a_group_member_change_stays_within_its_statement_budget() {
    let round_trips = RoundTrips::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(round_trips.clone()));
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
    let added = measured((&app, &pool, &round_trips), &id, add).await;
    let removed = measured((&app, &pool, &round_trips), &id, remove).await;
    let checks = foreign_key_queries(&pool).await;
    let (add_budget, remove_budget) = ((ADD.0, ADD.1 + checks), (REMOVE.0, REMOVE.1 + checks));

    let report = format!(
        "add: {} round trips (<= {}), {} nested (<= {}); remove: {} round trips (<= {}), {} \
         nested (<= {})",
        added.0,
        add_budget.0,
        added.1,
        add_budget.1,
        removed.0,
        remove_budget.0,
        removed.1,
        remove_budget.1
    );
    assert!(
        added.0 <= add_budget.0
            && added.1 <= add_budget.1
            && removed.0 <= remove_budget.0
            && removed.1 <= remove_budget.1,
        "a SCIM Group member change exceeds its budget: {report}"
    );
}
