// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the operator reads of each sink (#7882): what it delivered today and
//! last, what waits, and why it cannot deliver, the same on every replica and
//! after a restart; and one retry for every parked record. No openEHR spec
//! governs audit delivery: our own design.

use ferroehr::system_log::store::AuditStore;
use ferroehr::system_log::store::delivery::status::{DeliveryFailure, Destination, SinkView};
use ferroehr::system_log::store::delivery::{Due, Parked, Sink};
use sqlx::PgPool;

use crate::audit_delivery::{delivering_up_to, feeding, last_seq, record};

/// `store` with `count` records its feed may deliver.
async fn owing(pool: &PgPool, count: u32) -> AuditStore {
    let store = feeding(pool).await;
    store
        .write((1..=count).map(record).collect(), &[])
        .await
        .expect("the records");
    delivering_up_to(pool, &store, last_seq(pool).await).await;
    store
}

/// The next record the feed owes.
async fn next(store: &AuditStore) -> Due {
    let (next, _) = store.next_owed(Sink::FhirFeed).await.expect("the next");
    next.expect("a record is owed").0
}

/// Delivers the next record of the feed.
async fn deliver(store: &AuditStore) {
    let due = next(store).await;
    store
        .mark_delivered(Sink::FhirFeed, due)
        .await
        .expect("accepted");
}

/// The FHIR Feed as the view of `store` shows it.
async fn feed(store: &AuditStore) -> SinkView {
    let view = store.delivery_view().await.expect("the view");
    let mut sinks = view.sinks;
    assert_eq!(sinks.len(), 1, "the one sink with a cursor: {sinks:?}");
    sinks.remove(0)
}

/// A sink that delivers names its count of today and its last delivery, and
/// another replica, or this one after a restart, answers the same.
#[tokio::test]
async fn a_delivering_sink_counts_today_the_same_on_every_replica() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = owing(&pool, 3).await;
    for _ in 0..3 {
        deliver(&store).await;
    }
    let shown = feed(&store).await;
    assert_eq!((shown.delivered_today, shown.behind), (3, 0), "{shown:?}");
    assert!(shown.last_delivered_at.is_some(), "{shown:?}");
    assert_eq!(shown.oldest_waiting_at, None, "nothing waits: {shown:?}");
    assert_eq!(shown.last_error, None, "{shown:?}");
    let replica = AuditStore::new(pool.clone()).with_fhir_feed(true);
    assert_eq!(feed(&replica).await, shown, "the replica answers the same");
}

/// The records of an earlier UTC day are not of today, and the first
/// delivery of today starts its count.
#[tokio::test]
async fn an_earlier_days_deliveries_are_not_counted_today() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = owing(&pool, 3).await;
    deliver(&store).await;
    deliver(&store).await;
    sqlx::query("UPDATE audit.delivery_cursor SET delivered_on = delivered_on - 1")
        .execute(&pool)
        .await
        .expect("the day before");
    assert_eq!(feed(&store).await.delivered_today, 0);
    deliver(&store).await;
    assert_eq!(feed(&store).await.delivered_today, 1);
}

/// A sink that is behind names how many records wait and when the oldest was
/// recorded.
#[tokio::test]
async fn a_sink_that_is_behind_names_its_oldest_waiting_record() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = owing(&pool, 3).await;
    deliver(&store).await;
    let waiting = next(&store).await;
    let recorded: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT recorded_at FROM audit.audit_event WHERE seq = $1")
            .bind(waiting.id)
            .fetch_one(&pool)
            .await
            .expect("the oldest waiting record");
    let shown = feed(&store).await;
    assert_eq!(shown.behind, 2, "{shown:?}");
    assert_eq!(
        shown.oldest_waiting_at,
        Some(recorded.to_jiff().to_string()),
        "{shown:?}"
    );
}

/// The class of the last failed attempt stands, with its status, until the
/// repository accepts a record.
#[tokio::test]
async fn a_failure_stands_until_the_repository_accepts_a_record() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = owing(&pool, 1).await;
    for (failure, class, status) in [
        (DeliveryFailure::Connection, "connection", None),
        (DeliveryFailure::TlsHandshake, "tls_handshake", None),
        (DeliveryFailure::Timeout, "timeout", None),
        (DeliveryFailure::Write, "write", None),
        (DeliveryFailure::NotSent, "not_sent", None),
        (DeliveryFailure::Credentials, "credentials", None),
        (DeliveryFailure::Status(503), "status", Some(503)),
    ] {
        store
            .note_failure(Sink::FhirFeed, failure)
            .await
            .expect("noted");
        let error = feed(&store).await.last_error.expect("the failure stands");
        assert_eq!((error.class.as_str(), error.status), (class, status));
    }
    deliver(&store).await;
    assert_eq!(feed(&store).await.last_error, None, "it delivers again");
}

/// A repository that refuses a record answered, so the failure to reach it
/// is over; the record is counted among the parked.
#[tokio::test]
async fn a_refusal_ends_the_failure_to_reach_the_repository() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = owing(&pool, 2).await;
    store
        .note_failure(Sink::FhirFeed, DeliveryFailure::Connection)
        .await
        .expect("noted");
    let first = next(&store).await;
    store
        .park(Sink::FhirFeed, first, Parked::Unrenderable)
        .await
        .expect("parked");
    assert!(
        feed(&store).await.last_error.is_some(),
        "a record that cannot be rendered says nothing of the repository"
    );
    let second = next(&store).await;
    store
        .park(Sink::FhirFeed, second, Parked::Refused)
        .await
        .expect("parked");
    let shown = feed(&store).await;
    assert_eq!(shown.last_error, None, "{shown:?}");
    assert_eq!((shown.parked, shown.behind), (2, 0), "{shown:?}");
}

/// A sink the configuration names shows where it delivers; one it does not
/// name shows none.
#[tokio::test]
async fn a_configured_sink_names_its_destination() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = feeding(&pool).await;
    assert_eq!(feed(&store).await.destination, None);
    let expires: jiff::Timestamp = "2027-06-30T12:00:00Z".parse().expect("an instant");
    let shown = feed(
        &store.with_destinations(
            [(
                Sink::FhirFeed,
                Destination {
                    host: "arr.example".to_owned(),
                    port: 443,
                    certificate_expires: Some(expires),
                },
            )]
            .into(),
        ),
    )
    .await;
    assert_eq!(shown.format, "fhir_r4");
    let to = shown.destination.expect("the destination");
    assert_eq!((to.host.as_str(), to.port), ("arr.example", 443));
    assert_eq!(
        to.client_certificate_expires_at.as_deref(),
        Some("2027-06-30T12:00:00Z")
    );
}

/// One request offers every parked record again, oldest first, and leaves
/// one that retention removed first, which has nothing left to deliver.
#[tokio::test]
async fn one_retry_offers_every_parked_record_again() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let store = owing(&pool, 2).await;
    let mut refused = Vec::new();
    for _ in 0..2 {
        let due = next(&store).await;
        store
            .park(Sink::FhirFeed, due, Parked::Refused)
            .await
            .expect("parked");
        refused.push(due.id);
    }
    sqlx::query(
        "INSERT INTO audit.delivery_parked (sink, chain, record_id, reason) \
         VALUES ('fhir_feed', 'system', 1000000, 'reaped')",
    )
    .execute(&pool)
    .await
    .expect("a record retention removed");
    assert_eq!(store.retry_every_parked().await.expect("the retry"), 2);
    let mut offered = Vec::new();
    for _ in 0..2 {
        let due = next(&store).await;
        assert!(due.retry, "{due:?}");
        offered.push(due.id);
        store
            .mark_delivered(Sink::FhirFeed, due)
            .await
            .expect("accepted");
    }
    assert_eq!(offered, refused);
    let shown = feed(&store).await;
    assert_eq!(
        (shown.parked, shown.delivered_today),
        (1, 2),
        "a delivered retry counts, the removed record stays: {shown:?}"
    );
}
