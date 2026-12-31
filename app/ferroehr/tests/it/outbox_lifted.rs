// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a legal mark hid is in the change feed again, for every reader, when
//! the last mark on it is lifted, against a real `PostgreSQL` 18 (#8432).
//!
//! A reader that starts, goes on after a `410` or was restored from a backup
//! reads the record itself, which shows nothing a restriction or a research
//! objection hides. No openEHR spec governs eventing: our own
//! design/extension.

use std::time::Duration;

use ferroehr::db::acquire::acquire;
use ferroehr::extensions::outbox::{After, OutboxDomain, prune};
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::storage::erasure;
use ferroehr::storage::moved_documents;
use openehr_rm::draft::access_control::terminology::CallerKind;
use serde_json::Value;
use sqlx::Connection as _;

use crate::fixtures::{composition_by, uv};
use crate::outbox_access::{READER, Reader, envelopes, granted_feed};
use crate::outbox_withheld::{commits_of, committed, read_and_acknowledge};

/// Restricts `ehr`, or its document `vo_id` alone.
async fn restrict(svc: &FerroEhrService, ehr: EhrId, vo_id: Option<uuid::Uuid>) {
    svc.restrict_processing(ehr, vo_id.map(VoId), "gdpr-18-1-a", None)
        .await
        .expect("the restriction is recorded");
}

/// Lifts the restriction of `ehr`, or of its document `vo_id` alone.
async fn lift(svc: &FerroEhrService, ehr: EhrId, vo_id: Option<uuid::Uuid>) {
    svc.lift_restriction(ehr, vo_id.map(VoId))
        .await
        .expect("the restriction is lifted");
}

/// Prunes every row of the outbox, as when no reader is active, and returns
/// the highest `seq` pruned.
async fn prune_all(svc: &FerroEhrService, pool: &sqlx::PgPool) -> i64 {
    sqlx::query("UPDATE clinical.event_outbox_reader SET active = false")
        .execute(pool)
        .await
        .expect("the reader is inactive");
    prune(pool, Duration::ZERO).await.expect("prune");
    svc.reconcile_change_feed()
        .await
        .expect("the reader is granted again");
    sqlx::query_scalar("SELECT pruned_through FROM clinical.event_outbox_horizon")
        .fetch_one(pool)
        .await
        .expect("the horizon")
}

/// The envelopes the feed holds for `reader`, the entries of each in one
/// order, since a second event need not keep the order within a commit.
async fn events(svc: &FerroEhrService, reader: &Reader) -> Vec<Value> {
    envelopes(svc, reader, 100)
        .await
        .into_iter()
        .map(|(_, mut envelope)| {
            if let Some(versions) = envelope["versions"].as_array_mut() {
                versions.sort_by_key(Value::to_string);
            }
            envelope
        })
        .collect()
}

/// The events a lift writes say what the first events said: every commit of
/// the EHR, the creation, a new version and an attestation added later
/// included, oldest first.
#[tokio::test]
async fn the_events_after_a_lift_are_the_first_events() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let made = svc
        .create_composition(
            ehr,
            uv(&composition_by("attested", "a clinician"), "249", None),
        )
        .await
        .expect("the composition commits");
    crate::service_aql_attestation::attest(&svc, ehr, &made.version_uid(), "signed", false).await;
    committed(&svc, &pool, ehr, "another").await;

    let first = events(&svc, &system).await;
    assert_eq!(first.len(), 4, "one event per commit: {first:?}");
    assert!(
        first
            .iter()
            .any(|event| event["versions"][0]["change_type"] == "666"),
        "the attestation is a commit of its own: {first:?}"
    );
    read_and_acknowledge(&svc, &pool, &system).await;

    restrict(&svc, ehr, None).await;
    assert_eq!(events(&svc, &system).await, Vec::<Value>::new());
    lift(&svc, ehr, None).await;
    assert_eq!(events(&svc, &system).await, first);
}

/// A reader that lost rows to the prune and read the record under two marks is
/// told nothing at the lift of the first and every commit at the lift of the
/// second. The next restriction and its lift tell it again, by the same
/// contributions.
#[tokio::test]
async fn the_lift_of_the_last_mark_serves_what_it_hid() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let marked = crate::fixtures::create_ehr(&svc).await;
    committed(&svc, &pool, marked, "before the marks").await;
    restrict(&svc, marked, None).await;
    svc.set_research_objection(marked, true, None)
        .await
        .expect("the objection is recorded");
    let pruned = prune_all(&svc, &pool).await;
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, pruned)
        .await
        .expect("the reader goes on after the loss");

    let nothing = Vec::<Value>::new();
    lift(&svc, marked, None).await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        nothing,
        "the objection still stands"
    );
    svc.set_research_objection(marked, true, Some("public interest"))
        .await
        .expect("the objection is overridden");
    let commits = commits_of(&pool, marked).await;
    assert_eq!(commits.len(), 2);
    assert_eq!(read_and_acknowledge(&svc, &pool, &system).await, commits);
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        nothing,
        "and once"
    );

    restrict(&svc, marked, None).await;
    lift(&svc, marked, None).await;
    assert_eq!(read_and_acknowledge(&svc, &pool, &system).await, commits);
}

/// A reader restored from a backup asks from below a pruned row while its
/// cursor stands above it. It cannot acknowledge its way back, and the lift
/// tells it all the same.
#[tokio::test]
async fn a_restored_reader_hears_of_a_lifted_record() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let marked = crate::fixtures::create_ehr(&svc).await;
    committed(&svc, &pool, marked, "known before the restore").await;
    read_and_acknowledge(&svc, &pool, &system).await;
    prune_all(&svc, &pool).await;
    restrict(&svc, marked, None).await;

    let answer = svc
        .outbox_events(OutboxDomain::Clinical, READER, After::Seq(0), 100)
        .await
        .expect("read the feed");
    assert!(answer.is_err(), "the restored position is gone");

    lift(&svc, marked, None).await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        commits_of(&pool, marked).await
    );
}

/// The lift of a document's own restriction serves the commits that wrote it,
/// and the lift of its EHR's serves every other commit while the document
/// stays restricted.
#[tokio::test]
async fn a_document_is_told_at_the_lift_of_its_own_restriction() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let (document, its_commit) = committed(&svc, &pool, ehr, "restricted").await;
    let (_, other) = committed(&svc, &pool, ehr, "beside it").await;
    let creation = commits_of(&pool, ehr).await.remove(0);
    read_and_acknowledge(&svc, &pool, &system).await;

    restrict(&svc, ehr, Some(document)).await;
    lift(&svc, ehr, Some(document)).await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        std::slice::from_ref(&its_commit),
        "the document alone was hidden"
    );

    restrict(&svc, ehr, Some(document)).await;
    restrict(&svc, ehr, None).await;
    lift(&svc, ehr, None).await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        [creation, other],
        "the document is still restricted"
    );
    lift(&svc, ehr, Some(document)).await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        std::slice::from_ref(&its_commit)
    );

    restrict(&svc, ehr, None).await;
    restrict(&svc, ehr, Some(document)).await;
    lift(&svc, ehr, Some(document)).await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        Vec::<Value>::new(),
        "the EHR still hides it"
    );
    lift(&svc, ehr, None).await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        commits_of(&pool, ehr).await
    );
}

/// The lift of one document tells the attestation added to it with the version
/// that wrote it, and those of an archived document as those of one at hand.
#[tokio::test]
async fn the_lift_of_an_attested_and_archived_document_tells_all_its_commits() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    read_and_acknowledge(&svc, &pool, &system).await;
    let body = composition_by("attested", "a clinician");
    let made = svc
        .create_composition(ehr, uv(&body, "249", None))
        .await
        .expect("the composition commits");
    crate::service_aql_attestation::attest(&svc, ehr, &made.version_uid(), "signed", false).await;
    let first = events(&svc, &system).await;
    assert_eq!(first.len(), 2, "the version and its attestation: {first:?}");
    read_and_acknowledge(&svc, &pool, &system).await;
    committed(&svc, &pool, ehr, "another").await;
    read_and_acknowledge(&svc, &pool, &system).await;

    let document = Some(made.vo_id.0);
    for archived in [false, true] {
        restrict(&svc, ehr, document).await;
        if archived {
            svc.archive_ehrs(&[ehr]).await.expect("archive the EHR");
        }
        assert_eq!(events(&svc, &system).await, Vec::<Value>::new());
        lift(&svc, ehr, document).await;
        assert_eq!(events(&svc, &system).await, first, "archived: {archived}");
        read_and_acknowledge(&svc, &pool, &system).await;
    }
}

/// Of the marks lifted at once the last lift tells the reader, whichever that
/// is.
#[tokio::test]
async fn marks_lifted_at_once_leave_out_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let (document, _) = committed(&svc, &pool, ehr, "restricted itself").await;
    restrict(&svc, ehr, Some(document)).await;
    restrict(&svc, ehr, None).await;
    svc.set_research_objection(ehr, true, None)
        .await
        .expect("the objection is recorded");
    let pruned = prune_all(&svc, &pool).await;
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, pruned)
        .await
        .expect("the reader goes on after the loss");

    let (whole, own, objection) = tokio::join!(
        svc.lift_restriction(ehr, None),
        svc.lift_restriction(ehr, Some(VoId(document))),
        svc.set_research_objection(ehr, false, None),
    );
    whole.expect("the restriction of the EHR is lifted");
    own.expect("the restriction of the document is lifted");
    objection.expect("the objection is withdrawn");
    let told = read_and_acknowledge(&svc, &pool, &system).await;
    for commit in commits_of(&pool, ehr).await {
        assert!(told.contains(&commit), "{commit} is served: {told:?}");
    }
}

/// An EHR that is erased between the reading of its commits by a lift and the writing of
/// their events leaves none of them behind (GDPR Art. 17, #8785).
#[tokio::test]
async fn a_lift_beside_an_erasure_leaves_no_event() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    committed(&svc, &pool, ehr, "hidden").await;
    restrict(&svc, ehr, None).await;

    // The lift has read the commits when it asks for the lock of every outbox insert.
    let mut gate = sqlx::PgConnection::connect_with(&pool.connect_options())
        .await
        .expect("a connection of its own");
    sqlx::query("SELECT pg_advisory_lock(hashtext('clinical.event_outbox'), 0)")
        .execute(&mut gate)
        .await
        .expect("the outbox is held");
    let erase = async {
        let mut conn = acquire(&pool).await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        moved_documents::lock_ehrs(&mut tx, &[ehr])
            .await
            .expect("locked");
        erasure::delete_ehrs(&mut tx, &[ehr], None)
            .await
            .expect("the EHR goes");
        tx.commit().await.expect("the erasure ends");
    };
    // The lift of an erased EHR may be refused.
    let (_answer, ()) = tokio::join!(svc.lift_restriction(ehr, None), async {
        testkit::lock_waits::queued(&pool, 1)
            .await
            .expect("the lift waits for the outbox");
        let mut erase = std::pin::pin!(erase);
        // The erasure ends, or waits for the CONTRIBUTIONs where the lift holds them already.
        let ended = tokio::select! {
            () = erase.as_mut() => true,
            waits = testkit::lock_waits::queued(&pool, 2) => {
                waits.expect("the erasure waits for the lift");
                false
            }
        };
        gate.close().await.expect("the outbox is free");
        if !ended {
            erase.await;
        }
    });
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM clinical.event_outbox \
         WHERE ehr_id = $1 AND contribution_id IS NOT NULL",
    )
    .bind(ehr)
    .fetch_one(&pool)
    .await
    .expect("the outbox reads");
    assert_eq!(left, 0, "no event of the erased EHR");
}

/// Holds the rows of the restriction register of `ehr`, so a lift stops at them
/// until the connection closes.
async fn hold_register(pool: &sqlx::PgPool, ehr: EhrId) -> sqlx::PgConnection {
    let mut conn = sqlx::PgConnection::connect_with(&pool.connect_options())
        .await
        .expect("a connection of its own");
    sqlx::raw_sql("BEGIN")
        .execute(&mut conn)
        .await
        .expect("begin");
    sqlx::query("SELECT 1 FROM clinical.restriction WHERE ehr_id = $1 FOR UPDATE")
        .bind(ehr)
        .execute(&mut conn)
        .await
        .expect("the register is held");
    conn
}

/// Drives `lifting` until it waits for the register another transaction holds.
async fn until_it_waits<F>(pool: &sqlx::PgPool, lifting: &mut std::pin::Pin<&mut F>)
where
    F: Future,
{
    let waits = async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock' \
                   AND query LIKE 'UPDATE restriction SET lifted_at%')",
            )
            .fetch_one(pool)
            .await
            .expect("the sessions");
            if waiting {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        _ = lifting.as_mut() => panic!("the lift ended while the register was held"),
        waited = tokio::time::timeout(Duration::from_secs(30), waits) => {
            waited.expect("the lift reaches the register");
        }
    }
}

/// A reader that reads and acknowledges while a lift is under way is told
/// nothing before the lift stands, and every commit after it: of one document
/// and of a whole EHR.
#[tokio::test]
async fn a_reader_that_polls_during_a_lift_loses_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let (document, its_commit) = committed(&svc, &pool, ehr, "restricted").await;
    read_and_acknowledge(&svc, &pool, &system).await;

    for (vo_id, expected) in [
        (Some(document), vec![its_commit]),
        (None, commits_of(&pool, ehr).await),
    ] {
        restrict(&svc, ehr, vo_id).await;
        let held = hold_register(&pool, ehr).await;
        let mut lifting = std::pin::pin!(svc.lift_restriction(ehr, vo_id.map(VoId)));
        until_it_waits(&pool, &mut lifting).await;
        assert_eq!(
            read_and_acknowledge(&svc, &pool, &system).await,
            Vec::<Value>::new(),
            "nothing is told before the lift stands"
        );
        held.close().await.expect("the register is free");
        lifting.await.expect("the restriction is lifted");
        assert_eq!(read_and_acknowledge(&svc, &pool, &system).await, expected);
        assert_eq!(
            read_and_acknowledge(&svc, &pool, &system).await,
            Vec::<Value>::new(),
            "and once"
        );
    }
}

/// A lift that was cut off after it wrote the commits leaves the mark, and the
/// next one writes none of them a second time.
#[tokio::test]
async fn a_lift_that_was_cut_off_goes_on_where_it_stopped() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    committed(&svc, &pool, ehr, "note").await;
    read_and_acknowledge(&svc, &pool, &system).await;
    restrict(&svc, ehr, None).await;
    let rows = async || -> i64 {
        sqlx::query_scalar("SELECT max(seq) FROM clinical.event_outbox")
            .fetch_one(&pool)
            .await
            .expect("the highest row")
    };

    let held = hold_register(&pool, ehr).await;
    {
        let mut lifting = std::pin::pin!(svc.lift_restriction(ehr, None));
        until_it_waits(&pool, &mut lifting).await;
    }
    let written = rows().await;
    held.close().await.expect("the register is free");
    assert_eq!(
        events(&svc, &system).await,
        Vec::<Value>::new(),
        "the mark stands"
    );

    lift(&svc, ehr, None).await;
    assert_eq!(rows().await, written, "nothing is written twice");
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        commits_of(&pool, ehr).await
    );
}

/// A reader that holds a page from the time an objection was overridden is
/// refused its content once the override is withdrawn, so the next lift tells it
/// again, also when the reader acknowledges the page after that.
#[tokio::test]
async fn a_page_held_while_an_objection_stands_again_loses_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    committed(&svc, &pool, ehr, "note").await;
    read_and_acknowledge(&svc, &pool, &system).await;
    let object = async |objected: bool, ground: Option<&str>| {
        svc.set_research_objection(ehr, objected, ground)
            .await
            .expect("the objection is recorded");
    };
    object(true, None).await;
    object(true, Some("public interest")).await;
    let page = envelopes(&svc, &system, 100).await;
    let commits = commits_of(&pool, ehr).await;
    assert_eq!(page.len(), commits.len(), "the override tells every commit");

    object(true, None).await;
    object(false, None).await;
    let (last, _) = page.last().expect("a page");
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, *last)
        .await
        .expect("the page is acknowledged");
    assert_eq!(read_and_acknowledge(&svc, &pool, &system).await, commits);
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        Vec::<Value>::new(),
        "and once"
    );
}

/// The events of other records the feed holds while its cost is read.
const OTHERS: i64 = 20_000;

/// The pages a prune with nothing to take, or the look for events already told
/// again, may read whatever the feed holds.
const FEW_PAGES: i64 = 40;

/// The pages the one statement whose text contains `like` read, and its calls.
async fn pages_of(pool: &sqlx::PgPool, like: &str) -> (i64, i64) {
    sqlx::query_as(
        "SELECT coalesce(sum(shared_blks_hit + shared_blks_read), 0)::bigint, \
                coalesce(sum(calls), 0)::bigint \
           FROM pg_stat_statements \
          WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
            AND toplevel AND query NOT LIKE '%pg_stat_statements%' AND query LIKE $1",
    )
    .bind(like)
    .fetch_one(pool)
    .await
    .expect("pg_stat_statements reads")
}

/// A lift and a prune read the events they need by their key, not the feed,
/// which holds no index on the time an event was written (#8510).
#[tokio::test]
async fn a_lift_and_a_prune_read_no_more_as_the_feed_grows() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    committed(&svc, &pool, ehr, "marked").await;
    read_and_acknowledge(&svc, &pool, &system).await;
    restrict(&svc, ehr, None).await;
    sqlx::query(
        "INSERT INTO clinical.event_outbox (ehr_id, envelope, committed_at) \
         SELECT uuidv7(), jsonb_build_object('event', 'erase'), now() \
           FROM generate_series(1, $1::bigint)",
    )
    .bind(OTHERS)
    .execute(&pool)
    .await
    .expect("the feed grows");
    let tail: i64 = sqlx::query_scalar("SELECT max(seq) FROM clinical.event_outbox")
        .fetch_one(&pool)
        .await
        .expect("the tail");
    svc.outbox_acknowledge(OutboxDomain::Clinical, READER, tail)
        .await
        .expect("the reader has read the feed");
    sqlx::query("ANALYZE clinical.event_outbox")
        .execute(&pool)
        .await
        .expect("the statistics are those of the feed");
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it (shared_preload_libraries)");
    let evicted = testkit::statements::statement_window(&pool)
        .await
        .expect("the server counts every statement");

    lift(&svc, ehr, None).await;
    assert_eq!(
        read_and_acknowledge(&svc, &pool, &system).await,
        commits_of(&pool, ehr).await,
        "the reader is told what the mark hid"
    );
    let window = Duration::from_hours(24);
    assert_eq!(prune(&pool, window).await.expect("prune"), 0);

    for like in ["%hashtextextended(o.envelope%", "%pruned AS (%"] {
        let (pages, calls) = pages_of(&pool, like).await;
        assert!(calls > 0, "{like} ran");
        assert!(
            pages <= FEW_PAGES * calls,
            "{like}: {calls} calls read {pages} pages beside {OTHERS} events, over {FEW_PAGES} each"
        );
    }
    testkit::statements::assert_statements_kept(&pool, evicted)
        .await
        .expect("no statement was evicted from the count");
}

/// Beside a reader far behind, a prune reads what may go and not the events that
/// wait for the reader.
#[tokio::test]
async fn a_prune_beside_a_slow_reader_reads_none_of_its_backlog() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    committed(&svc, &pool, ehr, "read").await;
    read_and_acknowledge(&svc, &pool, &system).await;
    sqlx::query("UPDATE clinical.event_outbox SET committed_at = now() - interval '30 days'")
        .execute(&pool)
        .await
        .expect("what the reader has read is old");
    sqlx::query(
        "INSERT INTO clinical.event_outbox (ehr_id, envelope, committed_at) \
         SELECT uuidv7(), jsonb_build_object('event', 'erase'), now() - interval '30 days' \
           FROM generate_series(1, $1::bigint)",
    )
    .bind(OTHERS)
    .execute(&pool)
    .await
    .expect("the backlog grows");
    let window = Duration::from_hours(24);
    assert!(
        prune(&pool, window).await.expect("prune") > 0,
        "what the reader has read goes"
    );
    sqlx::query("VACUUM ANALYZE clinical.event_outbox")
        .execute(&pool)
        .await
        .expect("the statistics are those of the backlog");
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&pool)
        .await
        .expect("pg_stat_statements: the server loads it (shared_preload_libraries)");
    let evicted = testkit::statements::statement_window(&pool)
        .await
        .expect("the server counts every statement");
    assert_eq!(prune(&pool, window).await.expect("prune"), 0);
    let (pages, calls) = pages_of(&pool, "%pruned AS (%").await;
    assert!(calls > 0, "the prune ran");
    assert!(
        pages <= FEW_PAGES * calls,
        "{calls} calls read {pages} pages beside a backlog of {OTHERS}, over {FEW_PAGES} each"
    );
    testkit::statements::assert_statements_kept(&pool, evicted)
        .await
        .expect("no statement was evicted from the count");
}

/// The statements that write an event of a CONTRIBUTION, by file.
///
/// No foreign key ties an event to its CONTRIBUTION (#8785). Each of these writes both in
/// one transaction, holds the CONTRIBUTION, or takes the event from a row the erasure
/// deletes. A statement joins the list once it does one of the three.
#[test]
fn every_statement_that_writes_an_event_of_a_contribution_is_known() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("the folder is readable") {
            let path = entry.expect("the entry is readable").path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("the source is readable");
            let words: Vec<&str> = source.split_whitespace().filter(|w| *w != "\\").collect();
            let text = words.join(" ");
            for after in text.split("INTO event_outbox (").skip(1) {
                let (columns, _) = after.split_once(')').expect("the column list is closed");
                if columns.contains("contribution_id") {
                    let file = path
                        .strip_prefix(&root)
                        .expect("the file is below the root");
                    found.push(file.display().to_string());
                }
            }
        }
    }
    found.sort();
    assert_eq!(
        found,
        [
            "extensions/outbox/lifted.rs",
            "extensions/outbox/withheld.rs",
            "storage/version_repo/commit.rs",
            "storage/version_repo/guarded/text.rs",
        ]
    );
}
