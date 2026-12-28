// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A writer that outlives a restore of the database names no search token id
//! it learned before (#8571).

use super::super::gather::write_known;
use super::super::lean::LEAN_MAX;
use super::{indexed, tokens_of, writer};

/// The EHR `n` of these cases.
fn ehr(n: usize) -> String {
    format!("7d44b88c-4199-4bad-97dc-0000000009{n:02}")
}

/// The count retention moves.
async fn count(pool: &sqlx::PgPool) -> Option<i64> {
    sqlx::query_scalar("SELECT pg_sequence_last_value('audit.audit_search_token_epoch'::regclass)")
        .fetch_one(pool)
        .await
        .expect("the count reads")
}

/// The code of the caller's token the entry of `ehr` names.
async fn caller_of(pool: &sqlx::PgPool, ehr: &str) -> String {
    let own = *tokens_of(pool, ehr).await.last().expect("a token");
    sqlx::query_scalar("SELECT code FROM audit.audit_search_token WHERE id = $1")
        .bind(own)
        .fetch_one(pool)
        .await
        .expect("the token reads")
}

/// `size` entries of a writer that learned the caller's token go in after the
/// token table came back with that id given to another caller, under the same
/// count: each names its own caller.
#[expect(
    clippy::disallowed_methods,
    reason = "a test puts back a table as a restore does, on a raw pool connection"
)]
async fn written_after_a_restore(size: usize) {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (policy, known, mut conn) = writer(&pool).await;
    write_known(
        &mut conn,
        &known,
        &[indexed(&ehr(0), &policy, "nurse")],
        None,
    )
    .await
    .expect("the first write");
    assert!(known.tokens.held(), "the writer learned the ids");
    let learned = *tokens_of(&pool, &ehr(0)).await.last().expect("a token");
    let before = count(&pool).await;

    let mut tx = pool.begin().await.expect("begin");
    for statement in [
        "ALTER TABLE audit.audit_search_token DISABLE TRIGGER USER",
        "CREATE TEMPORARY TABLE dumped ON COMMIT DROP AS \
         SELECT id, parameter, system, code FROM audit.audit_search_token",
        "UPDATE dumped SET code = 'doctor' WHERE code = 'nurse'",
        "TRUNCATE audit.audit_search_token",
        "INSERT INTO audit.audit_search_token (id, parameter, system, code, digest) \
         OVERRIDING SYSTEM VALUE \
         SELECT id, parameter, system, code, audit.search_token_digest(parameter, system, code) \
           FROM dumped",
        "ALTER TABLE audit.audit_search_token ENABLE TRIGGER USER",
    ] {
        sqlx::query(statement)
            .execute(&mut *tx)
            .await
            .expect("the token table is put back");
    }
    // NOTE: our own design (#5762), a test commit of a restore that no request makes.
    tx.commit().await.expect("commit");
    assert_eq!(count(&pool).await, before, "the restored count is the same");
    assert_eq!(caller_of(&pool, &ehr(0)).await, "doctor");

    let entries: Vec<_> = (1..=size)
        .map(|n| indexed(&ehr(n), &policy, "nurse"))
        .collect();
    write_known(&mut conn, &known, &entries, None)
        .await
        .expect("the write, refused once and written again from the text");
    for n in 1..=size {
        assert_eq!(caller_of(&pool, &ehr(n)).await, "nurse");
        assert!(!tokens_of(&pool, &ehr(n)).await.contains(&learned));
    }
}

/// The statement of a small batch.
#[tokio::test]
async fn a_small_batch_after_a_restore_names_its_own_caller() {
    written_after_a_restore(1).await;
}

/// The statement of a larger one.
#[tokio::test]
async fn a_large_batch_after_a_restore_names_its_own_caller() {
    written_after_a_restore(LEAN_MAX + 1).await;
}
