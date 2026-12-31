// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The outbox feed against a real `PostgreSQL` 18: the reader registry
//! reconciled with the change-feed grants in the CDR, the cursor a reader
//! moves by acknowledging, and the retention prune that every active cursor
//! holds back (#4786, #4766, #3330, #5439).
//!
//! No openEHR spec governs eventing: our own design/extension.

use std::time::Duration;

use ferroehr::db::domain::DomainPools;
use ferroehr::extensions::outbox::{
    Acknowledged, After, Events, Horizon, OutboxDomain, Reconciled, acknowledge, horizon, prune,
    read, reconcile,
};
use ferroehr::service::FerroEhrService;
use sqlx::{Connection as _, PgPool};

/// The retention window the prune cases use.
const SEVEN_DAYS: Duration = Duration::from_hours(7 * 24);

/// The reader most of these tests register.
const READER: &str = "omop";

fn names(readers: &[&str]) -> Vec<String> {
    readers.iter().map(|&reader| reader.to_owned()).collect()
}

async fn seqs(pool: &PgPool) -> Vec<i64> {
    sqlx::query_scalar("SELECT seq FROM clinical.event_outbox ORDER BY seq")
        .fetch_all(pool)
        .await
        .expect("read outbox seqs")
}

async fn registry(pool: &PgPool) -> Vec<(String, i64, bool)> {
    sqlx::query_as(
        "SELECT reader, last_seq, active FROM clinical.event_outbox_reader ORDER BY reader",
    )
    .fetch_all(pool)
    .await
    .expect("read the registry")
}

/// Five EHR creations, one outbox row each, aged well past the window.
async fn seed_aged_rows(pool: &PgPool) -> Vec<i64> {
    let svc = FerroEhrService::new(&DomainPools::from_shared(pool));
    for _ in 0..5 {
        crate::fixtures::create_ehr(&svc).await;
    }
    sqlx::query("UPDATE clinical.event_outbox SET committed_at = now() - interval '30 days'")
        .execute(pool)
        .await
        .expect("back-date the commit instants");
    let seqs = seqs(pool).await;
    assert_eq!(seqs.len(), 5, "one outbox row per EHR creation");
    seqs
}

#[tokio::test]
async fn boot_registers_the_named_readers_and_deactivates_the_rest() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();

    let first = reconcile(&pool, &names(&["ferrobridge", READER]))
        .await
        .expect("first boot");
    assert_eq!(
        first,
        Reconciled {
            registered: names(&["ferrobridge", READER]),
            deactivated: Vec::new(),
            kept: true,
        }
    );
    let seeded = seed_aged_rows(&pool).await;
    assert_eq!(
        acknowledge(&pool, READER, seeded[1]).await.expect("ack"),
        Acknowledged::Moved
    );

    // The configuration drops `omop`: the next boot marks it inactive and
    // keeps its cursor.
    let second = reconcile(&pool, &names(&["ferrobridge"]))
        .await
        .expect("second boot");
    assert_eq!(
        second,
        Reconciled {
            registered: Vec::new(),
            deactivated: names(&[READER]),
            kept: true,
        }
    );
    assert_eq!(
        registry(&pool).await,
        [
            ("ferrobridge".to_owned(), 0, true),
            (READER.to_owned(), seeded[1], false),
        ]
    );
    assert_eq!(
        read(&pool, OutboxDomain::Clinical, READER, After::Cursor, 100)
            .await
            .expect("read"),
        None,
        "an inactive reader has no feed"
    );

    // Named again, it resumes where it left off.
    let third = reconcile(&pool, &names(&["ferrobridge", READER]))
        .await
        .expect("third boot");
    assert_eq!(third.registered, names(&[READER]));
    let resumed = read(&pool, OutboxDomain::Clinical, READER, After::Cursor, 100)
        .await
        .expect("read")
        .expect("an active reader")
        .expect("no row is pruned");
    assert_eq!(
        resumed
            .events
            .iter()
            .map(|event| event.seq)
            .collect::<Vec<_>>(),
        seeded[2..],
        "the feed starts after the kept cursor"
    );

    // A boot with no reader deactivates both.
    let off = reconcile(&pool, &[]).await.expect("boot with no reader");
    assert_eq!(off.deactivated, names(&["ferrobridge", READER]));
}

#[tokio::test]
async fn prune_stops_at_the_lowest_active_reader_cursor() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    reconcile(&pool, &names(&[READER])).await.expect("register");
    let seeded = seed_aged_rows(&pool).await;

    // The reader has acknowledged the first two rows only.
    acknowledge(&pool, READER, seeded[1])
        .await
        .expect("acknowledge");
    let pruned = prune(&pool, SEVEN_DAYS).await.expect("prune");
    assert_eq!(pruned, 2, "only the rows at or below the cursor are pruned");
    assert_eq!(
        seqs(&pool).await,
        seeded[2..],
        "every row the reader has not acknowledged survives the window"
    );

    // The reader catches up: the rest goes on the next pass.
    acknowledge(&pool, READER, seeded[4])
        .await
        .expect("acknowledge the tail");
    assert_eq!(prune(&pool, SEVEN_DAYS).await.expect("prune"), 3);
    assert_eq!(seqs(&pool).await, Vec::<i64>::new());
}

#[tokio::test]
async fn a_reader_the_configuration_dropped_holds_no_floor() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    reconcile(&pool, &names(&[READER])).await.expect("register");
    let seeded = seed_aged_rows(&pool).await;
    acknowledge(&pool, READER, seeded[0])
        .await
        .expect("acknowledge");

    reconcile(&pool, &[]).await.expect("the reader is dropped");
    assert_eq!(prune(&pool, SEVEN_DAYS).await.expect("prune"), 5);
    assert_eq!(seqs(&pool).await, Vec::<i64>::new());
}

#[tokio::test]
async fn a_row_inside_the_window_stays_whatever_the_cursor() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    reconcile(&pool, &names(&[READER])).await.expect("register");
    let svc = FerroEhrService::new(&DomainPools::from_shared(&pool));
    crate::fixtures::create_ehr(&svc).await;
    let fresh = seqs(&pool).await;
    acknowledge(&pool, READER, fresh[0])
        .await
        .expect("acknowledge");
    assert_eq!(prune(&pool, SEVEN_DAYS).await.expect("prune"), 0);
    assert_eq!(seqs(&pool).await, fresh);
}

/// The prune goes by `seq` up to the first row inside the window, so an old row
/// behind it, as a clock set back leaves one, goes once that row is old too (#8510).
#[tokio::test]
async fn an_old_row_behind_a_fresh_one_goes_with_it() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let seeded = seed_aged_rows(&pool).await;
    sqlx::query("UPDATE clinical.event_outbox SET committed_at = now() WHERE seq = $1")
        .bind(seeded[2])
        .execute(&pool)
        .await
        .expect("one row is fresh");
    assert_eq!(prune(&pool, SEVEN_DAYS).await.expect("prune"), 2);
    assert_eq!(
        seqs(&pool).await,
        seeded[2..],
        "nothing inside the window goes"
    );

    sqlx::query("UPDATE clinical.event_outbox SET committed_at = now() - interval '8 days'")
        .execute(&pool)
        .await
        .expect("the row ages");
    assert_eq!(prune(&pool, SEVEN_DAYS).await.expect("prune"), 3);
    assert_eq!(seqs(&pool).await, Vec::<i64>::new());
}

/// A row dated ahead, as a clock that ran wrong leaves one, stays until its time has passed
/// and holds back no old row behind it.
#[tokio::test]
async fn a_row_dated_ahead_holds_no_old_row_back() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let seeded = seed_aged_rows(&pool).await;
    sqlx::query(
        "UPDATE clinical.event_outbox SET committed_at = now() + interval '9 years' WHERE seq = $1",
    )
    .bind(seeded[1])
    .execute(&pool)
    .await
    .expect("one row is dated ahead");
    assert_eq!(prune(&pool, SEVEN_DAYS).await.expect("prune"), 4);
    assert_eq!(seqs(&pool).await, [seeded[1]]);
}

#[tokio::test]
async fn an_acknowledgement_moves_forward_and_never_past_the_tail() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    reconcile(&pool, &names(&[READER])).await.expect("register");
    let seeded = seed_aged_rows(&pool).await;

    assert_eq!(
        acknowledge(&pool, READER, seeded[2]).await.expect("ack"),
        Acknowledged::Moved
    );
    assert_eq!(
        acknowledge(&pool, READER, seeded[2]).await.expect("again"),
        Acknowledged::Moved,
        "acknowledging the cursor again changes nothing"
    );
    assert_eq!(
        acknowledge(&pool, READER, seeded[1]).await.expect("back"),
        Acknowledged::Behind { cursor: seeded[2] }
    );
    assert_eq!(
        acknowledge(&pool, READER, seeded[4] + 1)
            .await
            .expect("past"),
        Acknowledged::PastTail { tail: seeded[4] }
    );
    assert_eq!(
        acknowledge(&pool, "nobody", seeded[0])
            .await
            .expect("unknown"),
        Acknowledged::Unknown
    );
    assert_eq!(
        registry(&pool).await,
        [(READER.to_owned(), seeded[2], true)]
    );
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test reads the database on a raw pool connection, outside any request"
)]
async fn a_read_waits_for_a_commit_that_drew_a_lower_seq() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    reconcile(&pool, &names(&[READER])).await.expect("register");
    let svc = FerroEhrService::new(&DomainPools::from_shared(&pool));
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let contribution: uuid::Uuid =
        sqlx::query_scalar("SELECT contribution_id FROM clinical.event_outbox")
            .fetch_one(&pool)
            .await
            .expect("the seeded contribution");
    let tail = seqs(&pool).await[0];
    acknowledge(&pool, READER, tail)
        .await
        .expect("start at the tail");

    // A slow commit draws the next seq and stays open; a quick one draws the
    // seq after it and commits first.
    let mut slow = pool.acquire().await.expect("slow connection");
    let mut slow_tx = slow.begin().await.expect("begin the slow commit");
    ferroehr::storage::version_repo::commit::write_outbox(
        &mut slow_tx,
        contribution,
        Some(ehr),
        jiff::Timestamp::now(),
        Vec::new(),
    )
    .await
    .expect("the slow insert");
    let mut quick = pool.acquire().await.expect("quick connection");
    let mut quick_tx = quick.begin().await.expect("begin the quick commit");
    ferroehr::storage::version_repo::commit::write_outbox(
        &mut quick_tx,
        contribution,
        Some(ehr),
        jiff::Timestamp::now(),
        Vec::new(),
    )
    .await
    .expect("the quick insert");
    quick_tx.commit().await.expect("the quick commit");

    // The read cannot serve the quick row before the slow one ends.
    let reader_pool = pool.clone();
    let pending = tokio::spawn(async move {
        read(
            &reader_pool,
            OutboxDomain::Clinical,
            READER,
            After::Cursor,
            100,
        )
        .await
        .expect("read")
        .expect("an active reader")
        .expect("no row is pruned")
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !pending.is_finished(),
        "a read waits while a commit holds a lower seq"
    );
    slow_tx.commit().await.expect("the slow commit");
    let served = pending.await.expect("the read task");
    let served_seqs: Vec<i64> = served.events.iter().map(|event| event.seq).collect();
    assert_eq!(
        served_seqs.len(),
        2,
        "both rows are served: {served_seqs:?}"
    );
    assert!(
        served_seqs[0] < served_seqs[1],
        "in seq order: {served_seqs:?}"
    );
}

/// A caller of the request, for the feed's own-grant check.
fn caller(subject: &str) -> ferroehr::versioning::committer::CommitterIdentity {
    ferroehr::versioning::committer::CommitterIdentity {
        subject: subject.to_owned(),
        id_type: "oauth2",
        issuer: Some(crate::policy_fixtures::ISSUER.to_owned()),
        local_issuer: ferroehr::service::DEFAULT_SYSTEM_ID.into(),
        client: Some(subject.to_owned()),
        person: false,
        party: None,
        representative: false,
        bound: None,
        system: true,
        agent: None,
        external: None,
    }
}

/// A reader is named by a `read_change_feed` grant in the CDR, read on the
/// call with no restart: an ungranted name is `404`, a granted one is
/// registered and read, a caller whose own grant does not name it is `403`,
/// and the reader no grant names any more is inactive (#5439).
#[tokio::test]
async fn the_change_feed_grants_name_the_readers_and_who_reads_them() {
    use crate::policy_fixtures::{as_client, capability, granted, scope};
    use ferroehr::error::ServiceError;
    use ferroehr::versioning::committer::with_committer;

    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc =
        crate::policy_fixtures::granting(FerroEhrService::new(&DomainPools::from_shared(&pool)))
            .await;
    crate::fixtures::create_ehr(&svc).await;
    let ungranted = svc
        .outbox_events(OutboxDomain::Clinical, READER, After::Cursor, 10)
        .await
        .expect_err("no grant names the reader");
    assert!(
        matches!(ungranted, ServiceError::NotFound(_)),
        "{ungranted:?}"
    );

    let (_, omop_role) = granted(
        &svc,
        "omop-etl",
        &[capability("read_change_feed", &[scope("reader", READER)])],
    )
    .await;
    granted(
        &svc,
        "other-etl",
        &[capability("read_change_feed", &[scope("reader", "other")])],
    )
    .await;
    let events = as_client(
        &svc,
        "omop-etl",
        with_committer(
            Some(caller("omop-etl")),
            Box::pin(svc.outbox_events(OutboxDomain::Clinical, READER, After::Cursor, 10)),
        ),
    )
    .await
    .expect("the reader's own client reads it")
    .expect("no row is pruned");
    assert_eq!(events.len(), 1, "the EHR creation");
    let foreign = as_client(
        &svc,
        "other-etl",
        with_committer(
            Some(caller("other-etl")),
            Box::pin(svc.outbox_events(OutboxDomain::Clinical, READER, After::Cursor, 10)),
        ),
    )
    .await
    .expect_err("another reader's client reads it not");
    assert!(matches!(foreign, ServiceError::Forbidden(_)), "{foreign:?}");
    assert_eq!(
        registry(&pool).await,
        vec![(READER.to_owned(), 0, true), ("other".to_owned(), 0, true)],
        "the read registered every granted reader"
    );

    crate::policy_fixtures::delete(
        &svc,
        ferroehr::service::demographic::types::PartyKind::Role,
        &omop_role,
    )
    .await;
    svc.reconcile_change_feed().await.expect("reconciled");
    assert_eq!(
        registry(&pool).await,
        vec![(READER.to_owned(), 0, false), ("other".to_owned(), 0, true)],
        "the reader no grant names any more is inactive"
    );
}

/// A service whose change feed is granted to [`READER`], read outside any
/// request, with five aged EHR creations in its outbox.
async fn granted_with_aged_rows(pool: &PgPool) -> (FerroEhrService, Vec<i64>) {
    granted_over(&DomainPools::from_shared(pool), pool).await
}

/// [`granted_with_aged_rows`] of a service over `pools`.
async fn granted_over(pools: &DomainPools, pool: &PgPool) -> (FerroEhrService, Vec<i64>) {
    use crate::policy_fixtures::{capability, granted, scope};
    let svc = crate::policy_fixtures::granting(FerroEhrService::new(pools)).await;
    granted(
        &svc,
        "omop-etl",
        &[capability("read_change_feed", &[scope("reader", READER)])],
    )
    .await;
    svc.reconcile_change_feed().await.expect("reconciled");
    (svc, seed_aged_rows(pool).await)
}

/// The `seq`s of a read that answered events.
fn replayed(replay: Events) -> Vec<i64> {
    replay
        .expect("no row after the position is pruned")
        .iter()
        .map(|event| event.seq)
        .collect()
}

/// A reader that restored its own position reads again from below its
/// cursor, and the replay moves no cursor (#7368).
#[tokio::test]
async fn a_replay_from_below_the_cursor_serves_the_retained_rows() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, seeded) = granted_with_aged_rows(&pool).await;
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, seeded[4])
        .await
        .expect("acknowledge every row");

    let replay = svc
        .outbox_events(OutboxDomain::Clinical, READER, After::Seq(seeded[1]), 100)
        .await
        .expect("replay");
    assert_eq!(replayed(replay), seeded[2..]);
    let page = svc
        .outbox_events(OutboxDomain::Clinical, READER, After::Seq(0), 2)
        .await
        .expect("replay a page");
    assert_eq!(replayed(page), seeded[..2]);
    assert_eq!(
        svc.outbox_events(OutboxDomain::Clinical, READER, After::Cursor, 100)
            .await
            .expect("read from the cursor"),
        Ok(Vec::new()),
        "the cursor did not move back"
    );
    assert_eq!(
        registry(&pool).await,
        [(READER.to_owned(), seeded[4], true)]
    );
}

/// A position below a row the prune removed answers the horizon, naming the
/// oldest row kept, and a position at or above it still replays (#7368).
#[tokio::test]
async fn a_replay_from_below_the_pruned_rows_names_what_is_left() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, seeded) = granted_with_aged_rows(&pool).await;
    assert_eq!(
        horizon(&pool).await.expect("horizon"),
        Horizon {
            pruned_through: 0,
            oldest_seq: Some(seeded[0]),
        }
    );
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, seeded[1])
        .await
        .expect("acknowledge two rows");
    assert_eq!(prune(&pool, SEVEN_DAYS).await.expect("prune"), 2);
    let lost = Horizon {
        pruned_through: seeded[1],
        oldest_seq: Some(seeded[2]),
    };
    for position in [0, seeded[0]] {
        assert_eq!(
            svc.outbox_events(OutboxDomain::Clinical, READER, After::Seq(position), 100)
                .await
                .expect("replay"),
            Err(lost),
            "{position}"
        );
    }
    let kept = svc
        .outbox_events(OutboxDomain::Clinical, READER, After::Seq(seeded[1]), 100)
        .await
        .expect("replay from the horizon");
    assert_eq!(replayed(kept), seeded[2..]);
}

/// A reader that was inactive while the prune took rows after its cursor is
/// told so when it is granted again, and acknowledging the highest pruned
/// row lets it go on (#8243).
#[tokio::test]
async fn a_reader_granted_again_is_told_of_the_rows_it_lost() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, seeded) = granted_with_aged_rows(&pool).await;
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, seeded[1])
        .await
        .expect("acknowledge two rows");
    let off = reconcile(&pool, &[]).await.expect("no reader is granted");
    assert!(off.kept, "the reader would still resume without a loss");
    assert_eq!(prune(&pool, SEVEN_DAYS).await.expect("prune"), 5);
    let off = reconcile(&pool, &[]).await.expect("no reader is granted");
    assert!(
        !off.kept,
        "the reader lost rows, which its next read answers"
    );

    // The read finds the reader inactive and registers it again.
    let lost = Horizon {
        pruned_through: seeded[4],
        oldest_seq: None,
    };
    assert_eq!(
        svc.outbox_events(OutboxDomain::Clinical, READER, After::Cursor, 100)
            .await
            .expect("read"),
        Err(lost)
    );
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, seeded[4] + 1)
        .await
        .expect_err("no row past the highest pruned one was ever written");
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, seeded[4])
        .await
        .expect("the reader goes on after the rows it lost");
    crate::fixtures::create_ehr(&svc).await;
    let served = svc
        .outbox_events(OutboxDomain::Clinical, READER, After::Cursor, 100)
        .await
        .expect("read");
    assert_eq!(replayed(served).len(), 1, "the commit after it is served");
}

/// A reader registered for the first time lost nothing: it starts with the
/// oldest row the outbox holds (#8243).
#[tokio::test]
async fn a_new_reader_starts_at_the_oldest_row_held() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    reconcile(&pool, &names(&["ferrobridge"]))
        .await
        .expect("register");
    let seeded = seed_aged_rows(&pool).await;
    acknowledge(&pool, "ferrobridge", seeded[1])
        .await
        .expect("acknowledge");
    assert_eq!(prune(&pool, SEVEN_DAYS).await.expect("prune"), 2);

    reconcile(&pool, &names(&["ferrobridge", READER]))
        .await
        .expect("register a second reader");
    let events = read(&pool, OutboxDomain::Clinical, READER, After::Cursor, 100)
        .await
        .expect("read")
        .expect("an active reader")
        .map(|page| page.events);
    assert_eq!(replayed(events), seeded[2..]);
}

/// The top-level statements the test's database ran since the count began
/// whose text contains `like`, leaving out the test's own reads of the
/// statement table.
pub(crate) async fn statements_like(pool: &PgPool, like: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND toplevel AND query NOT LIKE '%pg_stat_statements%' AND query LIKE $1",
    )
    .bind(like)
    .fetch_one(pool)
    .await
    .expect("pg_stat_statements reads")
}

/// The reads the statement budget of an empty read is counted over.
const EMPTY_READS: i64 = 10;

/// The statements one read with nothing new may run under grants that did
/// not move: the grants revision read; when a transaction elsewhere in the
/// cluster holds the xmin back, so the revisions do not prove the grants copy
/// current, a second revision read and the repeatable-read confirmation
/// (`BEGIN`, the unseen-stamp read, `COMMIT`); then `BEGIN`, the outbox lock,
/// the cursor, the rows and `COMMIT`. The registry reconciliation (`BEGIN`,
/// two writes, `COMMIT`) is not among them.
const EMPTY_READ_STATEMENTS: i64 = 10;

/// The statements a new connection runs before its first query, each by its name.
/// They are the pool's work and no part of a read: the pool opens a connection when
/// another call has not given its own back yet, which a loaded machine makes likely.
const SESSION_SET_UP: [&str; 5] = [
    "SET search_path TO %",
    "SET client_connection_check_interval = %",
    "SET statement_timeout = %",
    "SET idle_in_transaction_session_timeout = %",
    "SET jit = %",
];

/// A read with nothing new, under grants that did not move since the
/// registry was reconciled, writes no registry and stays within
/// [`EMPTY_READ_STATEMENTS`] (#7478).
#[tokio::test]
async fn an_empty_read_under_unmoved_grants_writes_no_registry() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let (svc, seeded) = granted_over(&pools, &pool).await;
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, seeded[4])
        .await
        .expect("acknowledge every row");
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it (shared_preload_libraries)");
    let evicted = testkit::statements::statement_window(&pool)
        .await
        .expect("the statement counts reset");
    for _ in 0..EMPTY_READS {
        assert_eq!(
            svc.outbox_events(OutboxDomain::Clinical, READER, After::Cursor, 100)
                .await
                .expect("read"),
            Ok(Vec::new())
        );
    }
    let registry_writes = statements_like(&pool, "%INSERT INTO event_outbox_reader%").await
        + statements_like(&pool, "%UPDATE event_outbox_reader%").await;
    // One read of the counts: a connection opened between two would be in the second alone.
    let ran: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND toplevel AND query NOT LIKE '%pg_stat_statements%' AND query NOT LIKE ALL($1)",
    )
    .bind(SESSION_SET_UP.as_slice())
    .fetch_one(&pool)
    .await
    .expect("pg_stat_statements reads");
    let listed: Vec<(i64, String)> = sqlx::query_as(
        "SELECT calls, left(query, 120) FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND toplevel AND query NOT LIKE '%pg_stat_statements%' ORDER BY calls DESC, query",
    )
    .fetch_all(&pool)
    .await
    .expect("pg_stat_statements lists");
    testkit::statements::assert_statements_kept(&pool, evicted)
        .await
        .expect("no statement was evicted from the count");
    assert_eq!(
        registry_writes, 0,
        "an unmoved grant set writes no registry"
    );
    let limit = EMPTY_READ_STATEMENTS * EMPTY_READS;
    assert!(
        ran <= limit,
        "{EMPTY_READS} empty reads ran {ran} statements, over {limit}: {listed:#?}"
    );
}

/// A reader another replica's grants copy deactivated behind this replica's
/// back is registered again by the read and the acknowledgement, which then
/// serve it (#7478).
#[tokio::test]
async fn a_reader_deactivated_elsewhere_is_registered_again_on_the_call() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, seeded) = granted_with_aged_rows(&pool).await;
    let elsewhere = || {
        sqlx::query("UPDATE clinical.event_outbox_reader SET active = false WHERE reader = $1")
            .bind(READER)
            .execute(&pool)
    };
    elsewhere()
        .await
        .expect("another replica deactivates the reader");
    let events = svc
        .outbox_events(OutboxDomain::Clinical, READER, After::Cursor, 100)
        .await
        .expect("the read registers the reader again")
        .expect("no row is pruned");
    assert_eq!(events.len(), seeded.len());
    elsewhere()
        .await
        .expect("another replica deactivates the reader");
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, seeded[4])
        .await
        .expect("the acknowledgement registers the reader again");
    assert_eq!(
        registry(&pool).await,
        [(READER.to_owned(), seeded[4], true)]
    );
}
