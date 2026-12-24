// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `audit.search_tokens_of` keeps its plans on `PostgreSQL` 18, where it runs
//! statements of its own on every audit write (#8080). No openEHR spec
//! governs audit storage: our own design.

use sqlx::Connection as _;

/// The calls of the function on one connection.
const CALLS: i64 = 20;

/// The plans a statement may take over the calls: the five custom plans the
/// plan cache makes before it weighs the generic one, and the generic one
/// (`PostgreSQL` docs, `PREPARE`, "Notes").
const PLANS: i64 = 6;

/// Over [`CALLS`] calls with stored tokens, each statement of the function
/// that reads the tokens is planned at most [`PLANS`] times.
#[tokio::test]
async fn the_token_statements_settle_on_one_plan_on_18() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let version: i32 = sqlx::query_scalar("SELECT current_setting('server_version_num')::integer")
        .fetch_one(&pool)
        .await
        .expect("the server version");
    // NOTE: migration audit/0012: from 19 on the function is one statement and this setting is not made.
    if version >= 190_000 {
        return;
    }
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it (shared_preload_libraries)");
    testkit::statements::track_planning(&pool)
        .await
        .expect("the test role sets track_planning on its database");
    let mut conn = sqlx::PgConnection::connect(db.url())
        .await
        .expect("a session that counts its plans");
    // The extension stands in the first schema of the pool's path, which a new session lacks.
    sqlx::query(ferroehr::db::domain::Domain::Clinical.search_path())
        .execute(&mut conn)
        .await
        .expect("the path of the pool's sessions");
    let evicted = testkit::statements::statement_window(&mut conn)
        .await
        .expect("the statement counts reset");
    for _ in 0..CALLS {
        sqlx::query(
            "SELECT * FROM audit.search_tokens_of(ARRAY[1, 1], ARRAY['type', 'address'], \
             ARRAY[NULL, NULL]::text[], ARRAY['rest', '10.80.80.1'], ARRAY[true, false], 1)",
        )
        .execute(&mut conn)
        .await
        .expect("the tokens resolve");
    }
    let statements: Vec<(i64, i64, String)> = sqlx::query_as(
        "SELECT plans, calls, left(regexp_replace(query, '\\s+', ' ', 'g'), 160) \
         FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND NOT toplevel AND query LIKE '%audit.search_token_digest(%' ORDER BY plans DESC, query",
    )
    .fetch_all(&mut conn)
    .await
    .expect("pg_stat_statements reads");
    testkit::statements::assert_statements_kept(&mut conn, evicted)
        .await
        .expect("no statement evicted while the test counted them");
    assert!(
        statements.iter().any(|(_, calls, _)| *calls == CALLS),
        "the function's statements are counted: {statements:#?}"
    );
    let over: Vec<_> = statements
        .iter()
        .filter(|(plans, _, _)| *plans > PLANS)
        .collect();
    assert!(
        over.is_empty(),
        "planned more than {PLANS} times over {CALLS} calls: {over:#?}"
    );
}
