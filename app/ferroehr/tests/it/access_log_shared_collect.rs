// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The collection of shared parts (#5968): a shared part carries the latest
//! `retain_until` of the entries naming it, and the retention sweep removes
//! the parts past it that no entry names, in bounded batches. A part an
//! entry still names is never removed, and an orphan goes within a few
//! passes. No openEHR spec governs audit storage: our own design.

use jiff::Timestamp;
use openehr_base::containers::NonEmptyVec;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;
use openehr_rm::draft::access_log::access_log::access_log_record::AccessLogRecord;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use serde_json::json;
use sqlx::{Connection, PgPool};

use ferroehr::access_log::store::AccessLogStore;

/// The example entry with the uid and EHR of number `n`, kept until
/// `retain_until`.
fn entry(n: u32, retain_until: &str) -> AccessLogEntry {
    let mut value = crate::access_log_store::example();
    value["uid"]["value"] = json!(format!("0193f1a2-7c1e-7b4a-9f00-{n:012x}"));
    value["ehr_id"]["value"] = json!(format!("7d44b88c-4199-4bad-97dc-{n:012x}"));
    value["retention"]["retain_until"]["value"] = json!(retain_until);
    serde_json::from_value(value).expect("the example entry reads")
}

/// The grounds of a tombstone.
fn expiry() -> NonEmptyVec<DvCodedText> {
    let ground: DvCodedText = serde_json::from_value(json!({
        "_type": "DV_CODED_TEXT", "value": "retention period ended",
        "defining_code": { "terminology_id": { "value": "local" }, "code_string": "expired" }
    }))
    .expect("the ground reads");
    NonEmptyVec::new(vec![ground]).expect("one ground")
}

/// A date and time as the RM writes it.
fn at(value: &str) -> DvDateTime {
    serde_json::from_value(json!({ "_type": "DV_DATE_TIME", "value": value }))
        .expect("the time reads")
}

/// The shared parts held.
async fn parts(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM audit.access_log_shared")
        .fetch_one(pool)
        .await
        .expect("the shared parts")
}

/// Moves every shared part's `retain_until` to `date`, as the passing of
/// time would: the table refuses to lower it, so only its owner can.
#[expect(
    clippy::disallowed_methods,
    reason = "a test changes the stored parts on a raw pool connection, outside any request"
)]
async fn age_parts(pool: &PgPool, date: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    for statement in [
        "ALTER TABLE audit.access_log_shared DISABLE TRIGGER USER".to_owned(),
        format!("UPDATE audit.access_log_shared SET retain_until = '{date}'"),
        "ALTER TABLE audit.access_log_shared ENABLE TRIGGER USER".to_owned(),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *tx)
            .await
            .expect("the parts age");
    }
    tx.commit().await.expect("commit");
}

/// The date the sweep runs on: today.
fn today() -> jiff::civil::Date {
    Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .date()
}

/// A part keeps the `retain_until` of the entries that name it, which its
/// retention member states, and never one before the day the intake named
/// it; nothing shortens it.
#[tokio::test]
async fn a_shared_part_is_kept_as_long_as_its_entries() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = AccessLogStore::new(pool.clone());
    store
        .append(vec![
            entry(1, "2031-11-07"),
            entry(2, "2033-01-01"),
            entry(3, "2033-01-01"),
        ])
        .await
        .expect("the entries append");
    let kept: Vec<String> = sqlx::query_scalar(
        "SELECT retain_until::text FROM audit.access_log_shared ORDER BY retain_until",
    )
    .fetch_all(&pool)
    .await
    .expect("the parts");
    assert_eq!(kept, ["2031-11-07", "2033-01-01"], "one part per retention");
    store
        .append(vec![entry(4, "2020-01-01")])
        .await
        .expect("an entry kept to a past date");
    let raised: bool = sqlx::query_scalar(
        "SELECT bool_and(retain_until >= current_date) FROM audit.access_log_shared",
    )
    .fetch_one(&pool)
    .await
    .expect("the parts");
    assert!(
        raised,
        "a part the intake names today is kept today at least"
    );
    let lowered = sqlx::query("UPDATE audit.access_log_shared SET retain_until = retain_until - 1")
        .execute(&pool)
        .await
        .expect_err("a part's retention is never shortened");
    assert!(lowered.to_string().contains("never rewritten"), "{lowered}");
}

/// A part an entry still names is never collected, past its retention or
/// not; once the last entry naming it is a tombstone, the sweep removes it,
/// and orphaned parts go within a pass per batch.
#[tokio::test]
async fn the_sweep_collects_a_shared_part_once_no_entry_names_it() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = AccessLogStore::new(pool.clone());
    let written = store
        .append(vec![entry(1, "2025-01-01"), entry(2, "2025-01-01")])
        .await
        .expect("the entries append");
    store
        .seal_committed(&ferroehr::access_log::seal::ACCESS_LOG)
        .await
        .expect("the entries are sealed");
    age_parts(&pool, "2025-01-02").await;
    for _ in 0..3 {
        assert_eq!(
            store.collect_shared(today(), 1).await.expect("a pass"),
            0,
            "both entries name the part"
        );
    }
    let (first, second) = (&written[0], &written[1]);
    store
        .tombstone(first.uid.value(), at("2026-01-01T00:00:00Z"), expiry())
        .await
        .expect("the tombstone")
        .expect("the entry");
    assert_eq!(store.collect_shared(today(), 1).await.expect("a pass"), 0);
    assert_eq!(
        parts(&pool).await,
        1,
        "the other entry still names the part"
    );
    assert_eq!(
        store.read(second.uid.value()).await.expect("read"),
        Some(AccessLogRecord::AccessLogEntry(second.clone())),
        "the other entry reads back with its shared part"
    );
    store
        .tombstone(second.uid.value(), at("2026-01-01T00:00:00Z"), expiry())
        .await
        .expect("the tombstone")
        .expect("the entry");
    assert_eq!(store.collect_shared(today(), 1).await.expect("a pass"), 1);
    assert_eq!(parts(&pool).await, 0, "no entry names the part any more");

    sqlx::query(
        "INSERT INTO audit.access_log_shared (digest, content, retain_until) \
         SELECT sha256(convert_to(c, 'UTF8')), c, DATE '2025-01-01' \
           FROM (SELECT format('{\"n\":%s}', n) AS c FROM generate_series(1, 5) AS n) AS t",
    )
    .execute(&pool)
    .await
    .expect("five orphaned parts");
    let mut passes = 0;
    while store.collect_shared(today(), 2).await.expect("a pass") > 0 {
        passes += 1;
    }
    assert_eq!(passes, 3, "two parts a pass, five parts");
    assert_eq!(parts(&pool).await, 0, "every orphan is collected");
    let findings = crate::fixtures::verify_chain(&pool)
        .await
        .expect("the verifier");
    assert!(findings.is_empty(), "the log verifies: {findings:?}");
}

/// A part an intake write in flight names is skipped by the sweep, and once
/// the write commits the part is kept through the day the intake named it
/// (#5887).
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds an intake write open on a raw pool connection, outside any request"
)]
async fn the_sweep_skips_a_shared_part_an_intake_write_names() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = AccessLogStore::new(pool.clone());
    let written = store
        .append(vec![entry(1, "2025-01-01")])
        .await
        .expect("the entry appends");
    store
        .seal_committed(&ferroehr::access_log::seal::ACCESS_LOG)
        .await
        .expect("the entries are sealed");
    store
        .tombstone(written[0].uid.value(), at("2026-01-01T00:00:00Z"), expiry())
        .await
        .expect("the tombstone")
        .expect("the entry");
    age_parts(&pool, "2025-01-02").await;

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let mut second = entry(2, "2025-01-01");
    let intake =
        ferroehr::access_log::intake::IntakeEntry::of(&mut second, None).expect("the intake form");
    ferroehr::access_log::intake::take_in(
        &mut tx,
        &[intake],
        None,
        &std::collections::BTreeSet::new(),
        &ferroehr::access_log::intake::tokens::KnownTokens::default(),
        ferroehr::system_log::config::ReadDurability::BeforeAnswer,
    )
    .await
    .expect("the intake write");
    assert_eq!(
        store.collect_shared(today(), 10).await.expect("a pass"),
        0,
        "the part the write in flight names is skipped"
    );
    tx.commit().await.expect("the intake write commits");
    assert_eq!(
        store.collect_shared(today(), 10).await.expect("a pass"),
        0,
        "the part is kept through today"
    );
    store
        .seal_committed(&ferroehr::access_log::seal::ACCESS_LOG)
        .await
        .expect("the entries are sealed");
    assert!(
        matches!(
            store.read(second.uid.value()).await.expect("read"),
            Some(AccessLogRecord::AccessLogEntry(_))
        ),
        "the entry written beside the sweep reads back with its shared part"
    );
}

/// Two intake writes that both read a part's passed end and both raise it:
/// the second waits on the first's raise and, once that commits, finds the
/// part already kept as long as its entry needs, so it writes its entry and
/// leaves the part as it is (#6192).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds an intake write open on a raw pool connection, outside any request"
)]
async fn a_write_waiting_on_another_raise_of_a_part_writes_its_entry() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = AccessLogStore::new(pool.clone());
    store
        .append(vec![entry(1, "2099-01-01")])
        .await
        .expect("the first entry appends");
    age_parts(&pool, "2025-01-02").await;
    let digest: String =
        sqlx::query_scalar("SELECT encode(digest, 'hex') FROM audit.access_log_shared")
            .fetch_one(&pool)
            .await
            .expect("the one shared part");
    let mut first = entry(2, "2099-01-01");
    let first = ferroehr::access_log::intake::IntakeEntry::of(&mut first, None).expect("intake");
    let known = std::collections::BTreeSet::from([digest.as_str()]);

    let mut conn = pool.acquire().await.expect("connection");
    let mut raising = conn.begin().await.expect("begin");
    ferroehr::access_log::intake::take_in(
        &mut raising,
        &[first],
        None,
        &known,
        &ferroehr::access_log::intake::tokens::KnownTokens::default(),
        ferroehr::system_log::config::ReadDurability::BeforeAnswer,
    )
    .await
    .expect("the first write raises the part");
    let waiting = {
        let pool = pool.clone();
        let digest = digest.clone();
        tokio::spawn(async move {
            let mut second = entry(3, "2099-01-01");
            let second =
                ferroehr::access_log::intake::IntakeEntry::of(&mut second, None).expect("intake");
            let mut conn = pool.acquire().await.expect("connection");
            ferroehr::access_log::intake::take_in(
                &mut conn,
                &[second],
                None,
                &std::collections::BTreeSet::from([digest.as_str()]),
                &ferroehr::access_log::intake::tokens::KnownTokens::default(),
                ferroehr::system_log::config::ReadDurability::BeforeAnswer,
            )
            .await
        })
    };
    crate::commit_lock_order::wait_for_a_lock_waiter(&pool).await;
    raising.commit().await.expect("the first write commits");
    waiting
        .await
        .expect("the second write task")
        .expect("the second write meets the raised part and writes its entry");
    let kept: Vec<String> =
        sqlx::query_scalar("SELECT retain_until::text FROM audit.access_log_shared")
            .fetch_all(&pool)
            .await
            .expect("the parts");
    assert_eq!(kept, ["2099-01-01"]);
    let entries: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_entry")
        .fetch_one(&pool)
        .await
        .expect("the entries");
    assert_eq!(entries, 3, "every write stored its entry");
}

/// The entries whose shared part the store does not hold.
async fn dangling(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM audit.access_log_entry e WHERE e.shared IS NOT NULL \
         AND NOT EXISTS (SELECT 1 FROM audit.access_log_shared s WHERE s.digest = e.shared)",
    )
    .fetch_one(pool)
    .await
    .expect("the dangling entries")
}

/// A gathered writer that has learned the example entries' shared part kept
/// until 2099, the part then made an orphan past its end (its one entry
/// replaced by a tombstone, its end moved back), which the gathered writer
/// still knows stored: the worst state a write can meet a part it skips in.
async fn known_orphan(
    pool: &PgPool,
) -> (AccessLogStore, ferroehr::access_log::intake::GroupWriter) {
    let store = AccessLogStore::new(pool.clone());
    let writer = ferroehr::access_log::intake::GroupWriter::spawn(pool);
    let mut first = entry(1, "2099-01-01");
    let intake = ferroehr::access_log::intake::IntakeEntry::of(&mut first, None).expect("intake");
    writer
        .write(vec![intake])
        .await
        .expect("the first entry is written");
    store
        .seal_committed(&ferroehr::access_log::seal::ACCESS_LOG)
        .await
        .expect("the entries are sealed");
    store
        .tombstone(first.uid.value(), at("2026-01-01T00:00:00Z"), expiry())
        .await
        .expect("the tombstone")
        .expect("the entry");
    age_parts(pool, "2025-01-02").await;
    (store, writer)
}

/// Writes the example entry `n`, kept until 2099, through `writer`.
async fn write_known(writer: &ferroehr::access_log::intake::GroupWriter, n: u32) {
    let mut next = entry(n, "2099-01-01");
    let intake = ferroehr::access_log::intake::IntakeEntry::of(&mut next, None).expect("intake");
    writer
        .write(vec![intake])
        .await
        .expect("an entry naming a part the writer knows is written");
}

/// A shared part the gathered writer knows stored but the sweep removed is
/// written again with the next entry naming it, which never names a part the
/// store does not hold (#6005).
#[tokio::test]
async fn a_known_part_the_sweep_removed_is_written_again() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let (store, writer) = known_orphan(&pool).await;
    assert_eq!(store.collect_shared(today(), 10).await.expect("a pass"), 1);
    assert_eq!(parts(&pool).await, 0, "the sweep removed the orphan");
    write_known(&writer, 2).await;
    assert_eq!(parts(&pool).await, 1, "the part is stored again");
    assert_eq!(dangling(&pool).await, 0);
    store
        .seal_committed(&ferroehr::access_log::seal::ACCESS_LOG)
        .await
        .expect("the entries are sealed");
    assert!(
        crate::fixtures::verify_chain(&pool)
            .await
            .expect("verify")
            .is_empty(),
        "the chain verifies"
    );
}

/// The sweep racing gathered writes that skip the part it removes leaves no
/// entry naming a part the store does not hold, and every write succeeds
/// (#6005).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_sweep_racing_writes_of_a_known_part_leaves_no_entry_without_its_part() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let (store, writer) = known_orphan(&pool).await;
    let sweep = {
        let store = store.clone();
        tokio::spawn(async move {
            let mut removed = 0;
            for _ in 0..200 {
                removed += store.collect_shared(today(), 10).await.expect("a pass");
                tokio::task::yield_now().await;
            }
            removed
        })
    };
    let tasks = (2..42).map(|n| {
        let writer = writer.clone();
        tokio::spawn(async move { write_known(&writer, n).await })
    });
    for task in tasks.collect::<Vec<_>>() {
        task.await.expect("the write task");
    }
    let removed = sweep.await.expect("the sweep task");
    assert!(removed <= 1, "the sweep removes the orphan at most once");
    assert_eq!(
        dangling(&pool).await,
        0,
        "every entry's shared part is held"
    );
    assert_eq!(parts(&pool).await, 1);
    store
        .seal_committed(&ferroehr::access_log::seal::ACCESS_LOG)
        .await
        .expect("the entries are sealed");
    assert!(
        crate::fixtures::verify_chain(&pool)
            .await
            .expect("verify")
            .is_empty(),
        "the chain verifies"
    );
}

/// An orphaned part stays one day past its `retain_until` and goes the day
/// after: the day of grace that lets an intake statement name a part without
/// locking it (#6241).
#[tokio::test]
async fn the_sweep_keeps_an_orphaned_part_one_day_past_its_end() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = AccessLogStore::new(pool.clone());
    sqlx::query(
        "INSERT INTO audit.access_log_shared (digest, content, retain_until) \
         SELECT sha256(convert_to(c, 'UTF8')), c, current_date - 1 \
           FROM (SELECT '{\"grace\":1}'::text AS c) AS t",
    )
    .execute(&pool)
    .await
    .expect("an orphaned part that ended yesterday");
    assert_eq!(
        store.collect_shared(today(), 10).await.expect("a pass"),
        0,
        "a part that ended yesterday is kept"
    );
    let before_yesterday = today()
        .yesterday()
        .and_then(jiff::civil::Date::yesterday)
        .expect("a date");
    age_parts(&pool, &before_yesterday.to_string()).await;
    assert_eq!(
        store.collect_shared(today(), 10).await.expect("a pass"),
        1,
        "a part that ended the day before yesterday goes"
    );
    assert_eq!(parts(&pool).await, 0);
}

/// An intake statement that has to raise a part it left out, while the
/// sweep removes that part, waits on the sweep's row lock and is refused as
/// a serialization failure, so no entry names a part the store does not hold
/// (#6241).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[expect(
    clippy::disallowed_methods,
    reason = "a test holds the sweep's removal open on a raw pool connection, outside any request"
)]
async fn a_raise_that_meets_the_sweeps_removal_is_refused() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = AccessLogStore::new(pool.clone());
    let written = store
        .append(vec![entry(1, "2099-01-01")])
        .await
        .expect("the first entry appends");
    store
        .seal_committed(&ferroehr::access_log::seal::ACCESS_LOG)
        .await
        .expect("the entries are sealed");
    store
        .tombstone(written[0].uid.value(), at("2026-01-01T00:00:00Z"), expiry())
        .await
        .expect("the tombstone")
        .expect("the entry");
    age_parts(&pool, "2025-01-02").await;
    let digest: String =
        sqlx::query_scalar("SELECT encode(digest, 'hex') FROM audit.access_log_shared")
            .fetch_one(&pool)
            .await
            .expect("the one shared part");

    let mut conn = pool.acquire().await.expect("connection");
    let mut sweeping = conn.begin().await.expect("begin");
    sqlx::query("DELETE FROM audit.access_log_shared WHERE digest = decode($1, 'hex')")
        .bind(&digest)
        .execute(&mut *sweeping)
        .await
        .expect("the sweep's removal, held open");
    let raising = {
        let pool = pool.clone();
        let digest = digest.clone();
        tokio::spawn(async move {
            let mut second = entry(2, "2099-01-01");
            let second =
                ferroehr::access_log::intake::IntakeEntry::of(&mut second, None).expect("intake");
            let mut conn = pool.acquire().await.expect("connection");
            ferroehr::access_log::intake::take_in(
                &mut conn,
                &[second],
                None,
                &std::collections::BTreeSet::from([digest.as_str()]),
                &ferroehr::access_log::intake::tokens::KnownTokens::default(),
                ferroehr::system_log::config::ReadDurability::BeforeAnswer,
            )
            .await
        })
    };
    crate::commit_lock_order::wait_for_a_lock_waiter(&pool).await;
    sweeping.commit().await.expect("the removal commits");
    let refused = raising
        .await
        .expect("the write task")
        .expect_err("the raise found the part removed");
    let mut chain = Vec::new();
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(&refused);
    while let Some(error) = cause {
        chain.push(error.to_string());
        cause = error.source();
    }
    assert!(
        chain
            .iter()
            .any(|text| text.contains("removed while it was written")),
        "{chain:?}"
    );
    assert_eq!(dangling(&pool).await, 0, "no entry names the removed part");
}
