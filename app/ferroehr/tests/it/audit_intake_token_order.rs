// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An intake write of two render-policy runs stores the search tokens of
//! both in one order (#7272): a run that stored a token of its own while
//! another writer of tokens waited would otherwise hold it across the next
//! run's statement, and so would a write of a system record and an access-log
//! entry (#8550). No openEHR spec governs audit storage: our own design.

use std::time::{Duration, Instant};

use sqlx::PgPool;

use ferroehr::system_log::categories::CategoryMapConfig;
use ferroehr::system_log::event::{
    AccessDomain, AuditEvent, EventActionCode, EventOutcome, EventType, ObjectClass,
};
use ferroehr::system_log::render::RenderPolicy;
use ferroehr::system_log::store::{AuditRecord, AuditStore};

/// The test's gate: a trigger that holds each transaction of the test
/// database before its second token insert until the gate is open.
const GATE: [&str; 2] = [
    "CREATE FUNCTION audit.test_intake_gate() RETURNS trigger LANGUAGE plpgsql AS $$ \
     DECLARE n integer := coalesce(nullif(current_setting('test.intake_rows', true), ''), '0')::integer; \
     BEGIN \
       PERFORM set_config('test.intake_rows', (n + 1)::text, true); \
       IF n = 1 THEN PERFORM pg_advisory_xact_lock_shared(7272); END IF; \
       RETURN NEW; \
     END $$",
    "CREATE TRIGGER test_intake_gate BEFORE INSERT ON audit.audit_search_token \
     FOR EACH ROW EXECUTE FUNCTION audit.test_intake_gate()",
];

/// The render policy the store starts under.
fn first_policy() -> RenderPolicy {
    RenderPolicy {
        source_id: "ferroehr".to_owned(),
        enterprise_site_id: "site-1".to_owned(),
        server_host: "10.42.23.77".to_owned(),
        value_if_missing: "UNKNOWN".to_owned(),
        ..RenderPolicy::default()
    }
}

/// A failed login from `address`, a record of no access, written by its
/// columns; classified under `map` when one is given.
fn login(address: &str, map: Option<ferroehr::system_log::categories::MapDigest>) -> AuditRecord {
    let mut event = AuditEvent::new(
        EventActionCode::Execute,
        ObjectClass::Authentication,
        EventOutcome::MinorFailure,
    );
    event.event_type = Some(EventType::Login);
    event.client_ip = Some(address.to_owned());
    event.category_map_digest = map;
    AuditRecord {
        event,
        subject: None,
        entry: None,
        members: Vec::new(),
    }
}

/// A party read of `request` from `address`, a record that names its request;
/// classified under `map` when one is given.
fn party_read(
    request: &str,
    address: &str,
    map: Option<ferroehr::system_log::categories::MapDigest>,
) -> AuditRecord {
    let mut read = login(address, map);
    read.event.action = EventActionCode::Read;
    read.event.object = ObjectClass::Demographic;
    read.event.domain = AccessDomain::of(ObjectClass::Demographic);
    read.event.outcome = EventOutcome::Success;
    read.event.event_type = Some(EventType::rest("person_get"));
    read.event.object_id = Some("8fa1::ferroehr::1".to_owned());
    read.event.request_id = Some(request.to_owned());
    read
}

/// A read of a composition from `address`, an access the log covers by its
/// entry.
fn composition_read(address: &str) -> AuditRecord {
    let mut read = login(address, None);
    read.event.action = EventActionCode::Read;
    read.event.object = ObjectClass::Composition;
    read.event.domain = AccessDomain::of(ObjectClass::Composition);
    read.event.outcome = EventOutcome::Success;
    read.event.event_type = Some(EventType::rest("composition_get"));
    read.event.object_id = Some("8fa2::ferroehr::1".to_owned());
    read
}

/// The category map of the policy the tests put in force second.
fn second_map() -> CategoryMapConfig {
    toml::from_str(
        r#"
        [templates]
        "Lab Report" = ["Laboratory-Reports"]
        "#,
    )
    .expect("parse the second map")
}

/// The two records of one write: the first under the store's first policy,
/// the second under the policy in force, so the write takes two runs.
fn two_runs(
    first: &str,
    second: &str,
    map: ferroehr::system_log::categories::MapDigest,
) -> Vec<AuditRecord> {
    vec![login(first, Some(map)), login(second, None)]
}

/// Whether the address token of `low` has the lower digest. The candidates
/// share a length, so `low` also sorts first as text, the order a sorting
/// plan inserts them in.
async fn ordered(pool: &PgPool, low: &str, high: &str) -> bool {
    sqlx::query_scalar(
        "SELECT audit.search_token_digest('address', NULL, $1) \
              < audit.search_token_digest('address', NULL, $2)",
    )
    .bind(low)
    .bind(high)
    .fetch_one(pool)
    .await
    .expect("the token digests")
}

/// How many backends of the test database wait at the gate or for another
/// transaction.
async fn parked(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid \
         WHERE NOT l.granted AND l.locktype IN ('advisory', 'transactionid') \
         AND a.datname = current_database()",
    )
    .fetch_one(pool)
    .await
    .expect("pg_locks reads")
}

/// The address tokens `low` and `high` stored by another writer's one
/// statement, sorted by address as a sorting plan inserts them, committed.
#[expect(
    clippy::disallowed_methods,
    reason = "a test's writer of tokens holds its transaction on a raw pool connection"
)]
async fn stored_by_another(pool: &PgPool, low: &str, high: &str) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL enable_hashagg = off")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "SELECT * FROM audit.search_tokens_of(ARRAY[1, 1], ARRAY['address', 'address'], \
         ARRAY[NULL, NULL]::text[], ARRAY[$1, $2], ARRAY[false, false], 1)",
    )
    .bind(low)
    .bind(high)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// A write of two runs, the first of which names the token of higher digest,
/// stores its runs' tokens in one order before either run's insert.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_of_two_runs_and_another_token_writer_do_not_deadlock() {
    let db = testkit::db().await.expect("testkit database");
    let store = AuditStore::new(db.pool()).with_render_policy(first_policy());
    let map = first_policy()
        .compile()
        .expect("the first policy compiles")
        .categories
        .digest();
    store.change_render_policy(|policy| policy.categories = second_map());
    commits_beside_another_writer(&db.pool(), &store, |first, second| {
        two_runs(first, second, map)
    })
    .await;
}

/// A write of a system record, which names the token of higher digest, and of
/// an access-log entry stores the tokens of both in one order before either
/// insert.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_of_a_record_and_an_entry_and_another_token_writer_do_not_deadlock() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let store = AuditStore::new(pool.clone()).with_render_policy(first_policy());
    commits_beside_another_writer(&pool, &store, |first, second| {
        vec![login(first, None), composition_read(second)]
    })
    .await;
    let stored: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM audit.audit_event), \
                (SELECT count(*) FROM audit.access_log_entry)",
    )
    .fetch_one(&pool)
    .await
    .expect("the records read");
    assert_eq!(stored, (2, 2), "each write stored one of both");
}

/// The write of `records(high, low)`, two addresses of which the first has the
/// token of higher digest, is held at the gate after its first token beside
/// another writer of the same two tokens, and both commit.
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds the gate's advisory lock on a raw pool connection"
)]
async fn commits_beside_another_writer(
    pool: &PgPool,
    store: &AuditStore,
    records: impl Fn(&str, &str) -> Vec<AuditRecord>,
) {
    store
        .write(records("10.72.9.1", "10.72.9.2"), &[])
        .await
        .expect("the first write stores every token but the two addresses");

    let low = "10.72.0.1";
    let mut high = None;
    for last in 2..=9 {
        let candidate = format!("10.72.0.{last}");
        if ordered(pool, low, &candidate).await {
            high = Some(candidate);
            break;
        }
    }
    let high = high.expect("an address after 10.72.0.1 whose token digest is higher");
    for statement in GATE {
        sqlx::query(statement)
            .execute(pool)
            .await
            .expect("the test's gate");
    }
    let mut gate = pool.acquire().await.expect("the gate's connection");
    sqlx::query("SELECT pg_advisory_lock(7272)")
        .execute(&mut *gate)
        .await
        .expect("the gate closes");
    let write = tokio::spawn({
        let store = store.clone();
        let records = records(&high, low);
        async move { store.write(records, &[]).await }
    });
    let another = tokio::spawn({
        let pool = pool.clone();
        let high = high.clone();
        async move { stored_by_another(&pool, low, &high).await }
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while parked(pool).await < 2 {
        assert!(
            Instant::now() < deadline,
            "both writers reach the gate or wait for each other"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    sqlx::query("SELECT pg_advisory_unlock(7272)")
        .execute(&mut *gate)
        .await
        .expect("the gate opens");
    write
        .await
        .expect("the write settles")
        .expect("the write commits");
    another
        .await
        .expect("the other writer settles")
        .expect("the other writer commits");
}

/// A write of two runs whose records name their requests stores ahead of both
/// runs the very shared sets the runs name, so no run stores a set of its own
/// while another writer waits for it: a set stored ahead without the tokens of
/// the request would stand in the store with no record naming it.
#[tokio::test]
async fn the_sets_stored_ahead_of_two_runs_are_the_ones_their_records_name() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let store = AuditStore::new(pool.clone()).with_render_policy(first_policy());
    let map = first_policy()
        .compile()
        .expect("the first policy compiles")
        .categories
        .digest();
    store.change_render_policy(|policy| policy.categories = second_map());
    let records = vec![
        party_read("req-1", "10.72.8.1", Some(map)),
        login("10.72.8.2", None),
        party_read("req-2", "10.72.8.3", None),
    ];
    store
        .write(records, &[])
        .await
        .expect("the write of two runs commits");
    let policies: i64 =
        sqlx::query_scalar("SELECT count(DISTINCT render_policy) FROM audit.audit_event")
            .fetch_one(&pool)
            .await
            .expect("the policies read");
    assert_eq!(policies, 2, "the write took two runs");
    let (named, unnamed): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE s.named), count(*) FILTER (WHERE NOT s.named) \
         FROM (SELECT EXISTS (SELECT FROM audit.audit_event e \
                               WHERE -s.id = ANY (e.search_tokens)) AS named \
                 FROM audit.audit_search_set s) s",
    )
    .fetch_one(&pool)
    .await
    .expect("the sets read");
    assert_eq!(
        (named, unnamed),
        (2, 0),
        "the set of the two reads and the set of the sign-in, and no other"
    );
}
