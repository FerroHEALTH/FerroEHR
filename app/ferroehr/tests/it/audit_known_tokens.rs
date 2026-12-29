// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A system write that runs on its own names the `search_tokens` its writer
//! learned in place of the tokens' text (#7710): the record it stores names
//! the tokens a write from the text stores, and once retention deletes a
//! token the writer knew, the write is refused and resolved again from the
//! text. No openEHR spec
//! governs audit storage: our own design.

use jiff::Timestamp;
use sqlx::PgPool;

use ferroehr::system_log::event::{
    AuditEvent, EventActionCode, EventOutcome, EventType, ObjectClass,
};
use ferroehr::system_log::render::RenderPolicy;
use ferroehr::system_log::store::AuditStore;

/// A store writing under a fixed render policy.
fn store_over(pool: &PgPool) -> AuditStore {
    AuditStore::new(pool.clone()).with_render_policy(RenderPolicy {
        source_id: "ferroehr".to_owned(),
        enterprise_site_id: "site-1".to_owned(),
        server_host: "10.42.23.77".to_owned(),
        value_if_missing: "UNKNOWN".to_owned(),
        ..RenderPolicy::default()
    })
}

/// A party read by `user`: a record of no access to EHR data, kept by its
/// columns.
fn party_read(user: &str) -> AuditEvent {
    let mut event = AuditEvent::new(
        EventActionCode::Read,
        ObjectClass::Demographic,
        EventOutcome::Success,
    );
    user.clone_into(&mut event.user_id);
    event.client_ip = Some("10.0.0.9".to_owned());
    event.object_id = Some("8fa1::ferroehr::1".to_owned());
    event.event_type = Some(EventType::rest("person_get"));
    event.timestamp = Timestamp::now();
    event
}

/// The `search_tokens` of the record `id`.
async fn tokens_of(pool: &PgPool, id: uuid::Uuid) -> Vec<i32> {
    sqlx::query_scalar("SELECT search_tokens FROM audit.audit_event WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("the record's tokens")
}

/// A second record of the same caller and operation, written by the ids the
/// first write taught, names the tokens the first one does, and the chain
/// still verifies.
#[tokio::test]
async fn learned_search_tokens_name_the_tokens_their_text_resolved_to() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let store = store_over(&pool);
    let first = store
        .insert(&party_read("nurse"), None)
        .await
        .expect("the first write");
    let second = store
        .insert(&party_read("nurse"), None)
        .await
        .expect("the second write, by the learned ids");
    let tokens = tokens_of(&pool, first).await;
    assert!(
        tokens.first().is_some_and(|set| *set < 0),
        "a shared set and the caller's tokens: {tokens:?}"
    );
    assert_eq!(tokens_of(&pool, second).await, tokens);
    assert!(
        crate::fixtures::verify_chain(&pool)
            .await
            .expect("verify")
            .is_empty()
    );
}

/// A token retention deleted while the writer still knew the record's
/// `search_tokens` is never named by its old id: the statement is refused,
/// and the write runs again from the text, under a stored token.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test releases a token as retention does, on a raw pool connection"
)]
async fn a_token_retention_deleted_is_resolved_again_from_its_text() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let store = store_over(&pool);
    let first = store
        .insert(&party_read("leaving"), None)
        .await
        .expect("the first write");
    let gone = *tokens_of(&pool, first)
        .await
        .last()
        .expect("a token of the caller's own");
    let mut tx = pool.begin().await.expect("begin");
    for statement in [
        "ALTER TABLE audit.audit_event DISABLE TRIGGER USER",
        "UPDATE audit.audit_event SET search_tokens = '{}'",
        "ALTER TABLE audit.audit_event ENABLE TRIGGER USER",
        "SELECT audit.lock_search_tokens()",
        "SELECT set_config('ferroehr.audit_reaping', 'on', true)",
    ] {
        sqlx::query(statement)
            .execute(&mut *tx)
            .await
            .expect("retention's setting");
    }
    let released: i64 = sqlx::query_scalar("SELECT audit.release_search_tokens(ARRAY[$1])")
        .bind(gone)
        .fetch_one(&mut *tx)
        .await
        .expect("retention releases the token no record names");
    // NOTE: our own design (#5762), a test commit of retention that no request makes.
    tx.commit().await.expect("commit");
    assert!(released >= 1, "the caller's token is deleted");
    let second = store
        .insert(&party_read("leaving"), None)
        .await
        .expect("the write, refused once and written again from the text");
    let tokens = tokens_of(&pool, second).await;
    assert!(
        !tokens.contains(&gone),
        "the deleted id is named: {tokens:?}"
    );
    let missing: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM unnest($1::integer[]) AS k(id) WHERE k.id > 0 \
         AND NOT EXISTS (SELECT FROM audit.audit_search_token t WHERE t.id = k.id)",
    )
    .bind(&tokens)
    .fetch_one(&pool)
    .await
    .expect("the tokens read");
    assert_eq!(
        missing, 0,
        "the record names only stored tokens: {tokens:?}"
    );
}

/// A write after the database was restored under the writer names no id the
/// writer learned before, though the restored store holds the same token
/// count: the token table came back with the caller's id given to another
/// caller (#8571).
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test puts back a table as a restore does, on a raw pool connection"
)]
async fn a_write_after_a_restore_names_no_id_learned_before_it() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let store = store_over(&pool);
    let first = store
        .insert(&party_read("nurse"), None)
        .await
        .expect("the first write");
    let learned: i32 = sqlx::query_scalar(
        "SELECT id FROM audit.audit_search_token WHERE code = 'nurse' AND id = ANY ($1::integer[])",
    )
    .bind(tokens_of(&pool, first).await)
    .fetch_one(&pool)
    .await
    .expect("the caller's own token");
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
    let second = store
        .insert(&party_read("nurse"), None)
        .await
        .expect("the write, refused once and written again from the text");
    let tokens = tokens_of(&pool, second).await;
    assert!(
        !tokens.contains(&learned),
        "an id of another caller is named: {tokens:?}"
    );
    let named: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM audit.audit_search_token t \
          WHERE t.id = ANY ($1::integer[]) AND t.code = 'nurse')",
    )
    .bind(&tokens)
    .fetch_one(&pool)
    .await
    .expect("the tokens read");
    assert!(named, "the record names its own caller: {tokens:?}");
}
