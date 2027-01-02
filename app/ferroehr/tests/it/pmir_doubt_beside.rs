// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What changes beside a move out of a record two patients can be of (#8864): a
//! restriction and an attestation refuse the move, a version nobody read does not go, and
//! no document stands in a record that is said to be empty. No openEHR spec governs it: our
//! own design.

use std::cell::Cell;

use ferroehr::db::acquire::acquire;
use ferroehr::db::domain::Domain;
use ferroehr::db::{DbConfig, connect_domain};
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use ferrohealth_config::units::Duration;
use serde_json::json;
use sqlx::Connection;
use uuid::Uuid;

use crate::fixtures::{composition, uv};
use crate::pmir_doubt::Two;
use crate::pmir_doubt_back::{copy_in, takes_back};
use crate::pmir_doubt_record::writes;
use crate::pmir_doubt_sorted::{
    document, empties, latest, moves, moves_read, nobody_can_tell, nobodys, object, told,
};
use crate::pmir_person::consumer;

/// How many sessions wait for a lock in this database.
pub(crate) async fn waiting(pool: &sqlx::PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity \
          WHERE datname = current_database() AND cardinality(pg_blocking_pids(pid)) > 0",
    )
    .fetch_one(pool)
    .await
    .expect("who waits reads")
}

/// Does `work` while another transaction that ran `statements`, each by the id `$1` of
/// `document`, is open, which commits once `sessions` wait for a lock or the work is over.
pub(crate) async fn beside<T>(
    pool: &sqlx::PgPool,
    (statements, document): (&[&'static str], Uuid),
    sessions: i64,
    work: impl Future<Output = T>,
) -> T {
    let mut conn = acquire(pool).await.expect("a connection");
    let mut other = conn.begin().await.expect("a transaction");
    for &statement in statements {
        sqlx::query(statement)
            .bind(document)
            .execute(&mut *other)
            .await
            .expect("the other act writes");
    }
    let over = Cell::new(false);
    let commit = async {
        while !over.get() && waiting(pool).await < sessions {
            tokio::task::yield_now().await;
        }
        other.commit().await.expect("the other act commits");
    };
    let working = async {
        let done = work.await;
        over.set(true);
        done
    };
    let (done, ()) = tokio::join!(working, commit);
    done
}

/// Moves the document [`beside`] a transaction that ran `statements` on it.
async fn moved_beside(
    svc: &FerroEhrService,
    pool: &sqlx::PgPool,
    statements: &[&'static str],
) -> (Result<SortedRecord, ServiceError>, Uuid) {
    let (two, document, own) = nobodys(svc).await;
    let read = [latest(svc, two.ehr, document).await];
    let moving = moves_read(svc, two.ehr, &read, Some(own), false);
    let moved = beside(pool, (statements, document), 1, moving).await;
    (moved, document)
}

/// A restriction of the document `$1`, as somebody sets one.
pub(crate) const RESTRICTS: [&str; 2] = [
    "INSERT INTO clinical.restriction (ehr_id, vo_id, ground) \
     SELECT ehr_id, vo_id, 'gdpr-18-1-a' FROM clinical.vo_head WHERE vo_id = $1",
    "UPDATE clinical.ehr SET restricted_at = restricted_at \
      WHERE id = (SELECT ehr_id FROM clinical.vo_head WHERE vo_id = $1)",
];

/// A hold of a professional on the document `$1`, as one is placed.
const HOLDS_BACK: [&str; 2] = [
    "INSERT INTO clinical.access_delay (ehr_id, vo_id, basis, withheld_until) \
     SELECT ehr_id, vo_id, 'professional', now() + interval '1 day' \
       FROM clinical.vo_head WHERE vo_id = $1",
    "UPDATE clinical.vo_head SET person_withheld_until = now() + interval '1 day' \
      WHERE vo_id = $1",
];

/// A record nobody can place with two documents, in the order a move takes them, and the
/// record of the second patient's own.
async fn with_two(svc: &FerroEhrService) -> (Two, [Uuid; 2], EhrId) {
    let two = Two::as_one(svc).await;
    let mut documents = [
        object(&document(svc, two.ehr).await),
        object(&document(svc, two.ehr).await),
    ];
    documents.sort_unstable();
    let own = nobody_can_tell(svc, &two).await;
    (two, documents, own)
}

/// Whether `document` still stands where it was written.
async fn stands(pool: &sqlx::PgPool, document: Uuid) -> bool {
    sqlx::query_scalar("SELECT lifecycle_state <> '523' FROM clinical.vo_head WHERE vo_id = $1")
        .bind(document)
        .fetch_one(pool)
        .await
        .expect("the document reads")
}

#[tokio::test]
async fn a_restriction_that_commits_beside_a_move_refuses_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pool = db.pool();

    let (refused, document) = moved_beside(&svc, &pool, &RESTRICTS).await;

    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    assert!(stands(&pool, document).await, "it stays with it");
}

#[tokio::test]
async fn a_hold_that_commits_beside_a_move_goes_along() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pool = db.pool();

    let (moved, document) = moved_beside(&svc, &pool, &HOLDS_BACK).await;

    let copy = copy_in(&moved.expect("it goes"));
    assert!(!stands(&pool, document).await, "it is moved");
    let withheld = svc.is_object_withheld(VoId(copy)).await;
    assert!(withheld.expect("the mark reads"), "the copy is held");
}

/// The patient could read the copy before a professional explained it (EHDS Art. 3(3)).
#[tokio::test]
async fn a_document_a_professional_holds_back_goes_and_comes_back_with_the_hold() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pool = db.pool();
    let (two, document, own) = nobodys(&svc).await;
    let holds = async |document: Uuid| {
        for statement in HOLDS_BACK {
            sqlx::query(statement)
                .bind(document)
                .execute(&pool)
                .await
                .expect("held back");
        }
    };
    let held = async || -> bool {
        sqlx::query_scalar(
            "SELECT bool_and(coalesce(person_withheld_until > now(), false)) \
               FROM clinical.vo_head WHERE kind = 'COMPOSITION' AND lifecycle_state <> '523'",
        )
        .fetch_one(&pool)
        .await
        .expect("what stands reads")
    };
    holds(document).await;
    let record = moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("it goes");
    let copy = copy_in(&record);
    assert!(held().await, "the copy is held");

    sqlx::query("UPDATE clinical.access_delay SET released_at = now()")
        .execute(&pool)
        .await
        .expect("released");
    holds(copy).await;
    takes_back(&svc, two.ehr, &[document])
        .await
        .expect("it comes back");
    assert!(!stands(&pool, copy).await, "it is gone there");
    assert!(held().await, "what came back is held");
}

/// Two administrators move a document each out of the same record into the same one.
#[tokio::test]
async fn two_orders_on_one_record_are_both_carried_out() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pool = db.pool();
    let (two, [one, other], own) = with_two(&svc).await;
    let shares = ["SELECT FROM clinical.ehr WHERE id = \
                   (SELECT ehr_id FROM clinical.vo_head WHERE vo_id = $1) FOR SHARE"];
    let (this, that) = ([one], [other]);
    let orders = async {
        tokio::join!(
            moves(&svc, two.ehr, &this, Some(own)),
            moves(&svc, two.ehr, &that, Some(own))
        )
    };

    let (first, second) = beside(&pool, (&shares, one), 2, orders).await;

    first.expect("the one is carried out");
    second.expect("and so is the other");
    assert!(!stands(&pool, one).await && !stands(&pool, other).await);
}

#[tokio::test]
async fn an_order_that_stops_on_the_way_says_how_many_are_moved() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pool = db.pool();
    let (two, [first, second], own) = with_two(&svc).await;
    let both = [first, second];
    let moving = moves(&svc, two.ehr, &both, Some(own));

    let refused = beside(&pool, (&RESTRICTS, second), 1, moving)
        .await
        .expect_err("the second one is restricted");

    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused:?}");
    let said = refused.to_string();
    assert!(
        said.contains(&second.to_string()) && said.contains("1 of 2 documents are moved"),
        "{said}"
    );
    assert!(!stands(&pool, first).await, "the first one is moved");
    assert!(stands(&pool, second).await, "the second one is not");
}

/// The server ends a session that is idle in a transaction for too long; the one that keeps
/// the decision waits for as long as the documents take.
#[tokio::test]
async fn a_way_back_keeps_its_lock_past_the_idle_limit() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pool = db.pool();
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut other = conn.begin().await.expect("a transaction");
    sqlx::query("SELECT FROM clinical.ehr WHERE id = $1 FOR UPDATE")
        .bind(two.ehr.0)
        .execute(&mut *other)
        .await
        .expect("the record is held");
    let limit = format!(
        "ALTER DATABASE \"{}\" SET idle_in_transaction_session_timeout = '5s'",
        db.name()
    );
    sqlx::query(sqlx::AssertSqlSafe(limit))
        .execute(&pool)
        .await
        .expect("the limit is set for each new session");
    // Without a limit of their own its sessions have that of the database.
    let mut config = DbConfig::new(db.url().to_owned());
    config.max_connections = Some(4);
    config.min_connections = Some(0);
    config.statement_timeout = Duration::ZERO;
    let party = connect_domain(&config, Domain::Party)
        .await
        .expect("the party pool");
    let svc = svc.with_demographic_pool(party);
    svc.grants().refresh().await.expect("the grants read");
    let over = Cell::new(false);
    let back = async {
        let back = takes_back(&svc, two.ehr, &[document]).await;
        over.set(true);
        back
    };
    let release = async {
        while !over.get() && waiting(&pool).await == 0 {
            tokio::task::yield_now().await;
        }
        // This session is idle after the one under test, so the server has ended that one
        // too, if it does, once this one is gone.
        let mut idle = sqlx::PgConnection::connect(db.url())
            .await
            .expect("a session");
        let mut began = idle.begin().await.expect("a transaction");
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *began)
            .await
            .expect("its backend");
        while !over.get() && lives(&pool, pid).await {
            tokio::task::yield_now().await;
        }
        other.commit().await.expect("the record is free");
    };

    let (back, ()) = tokio::join!(back, release);

    back.expect("it comes back");
    assert!(told(&svc, own).await, "the doubt stands");
}

/// Whether the backend `pid` is there.
async fn lives(pool: &sqlx::PgPool, pid: i32) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_stat_activity WHERE pid = $1)")
        .bind(pid)
        .fetch_one(pool)
        .await
        .expect("who is there reads")
}

#[tokio::test]
async fn an_attestation_that_commits_beside_a_move_refuses_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pool = db.pool();
    let attests = ["INSERT INTO clinical.vo_attestation \
           (vo_id, sys_version, contribution_id, at_committal, data) \
         SELECT vo_id, sys_version, contribution_id, false, '{\"_type\": \"ATTESTATION\"}' \
           FROM clinical.version WHERE vo_id = $1"];

    let (refused, document) = moved_beside(&svc, &pool, &attests).await;

    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    assert!(stands(&pool, document).await, "it stays with it");
}

/// Somebody writes another version after the one that was read.
#[tokio::test]
async fn a_version_nobody_read_does_not_go() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    let read = latest(&svc, two.ehr, document).await;
    let body = composition("another finding");
    svc.update_composition(two.ehr, VoId(document), uv(&body, "251", Some(&read)))
        .await
        .expect("changed");

    let refused = moves_read(&svc, two.ehr, &[read], Some(own), false).await;

    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    assert!(stands(&db.pool(), document).await);
    let now = latest(&svc, two.ehr, document).await;
    moves_read(&svc, two.ehr, &[now], Some(own), false)
        .await
        .expect("the version that was read goes");
}

#[tokio::test]
async fn a_move_names_one_version_of_each_document() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let (two, document, own) = nobodys(&svc).await;
    let read = latest(&svc, two.ehr, document).await;
    let other = format!("{document}::elsewhere.example::1");
    for versions in [vec![], vec![document.to_string()], vec![read, other]] {
        let refused = moves_read(&svc, two.ehr, &versions, Some(own), false).await;
        assert!(
            matches!(refused, Err(ServiceError::BadRequest(_))),
            "{versions:?}: {refused:?}"
        );
    }
}

/// A document comes back, and somebody says that the record is empty before it stands there.
#[tokio::test]
async fn a_document_that_comes_back_beside_the_end_of_the_doubt_leaves_the_record_in_doubt() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pool = db.pool();
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut other = conn.begin().await.expect("a transaction");
    sqlx::query("SELECT FROM clinical.ehr WHERE id = $1 FOR UPDATE")
        .bind(two.ehr.0)
        .execute(&mut *other)
        .await
        .expect("the record is held");
    let (held, over) = (Cell::new(false), Cell::new(false));
    let back = async {
        let back = takes_back(&svc, two.ehr, &[document]).await;
        held.set(true);
        back
    };
    let empty = async {
        while !held.get() {
            tokio::task::yield_now().await;
        }
        let said = empties(&svc, two.ehr).await;
        over.set(true);
        said
    };
    let release = async {
        while !held.get() && waiting(&pool).await == 0 {
            tokio::task::yield_now().await;
        }
        held.set(true);
        while !over.get() && waiting(&pool).await < 2 {
            tokio::task::yield_now().await;
        }
        other.commit().await.expect("the record is free");
    };

    let (back, empty, ()) = tokio::join!(back, empty, release);

    back.expect("it comes back");
    assert!(matches!(empty, Err(ServiceError::Conflict(_))), "{empty:?}");
    assert!(told(&svc, own).await, "the doubt stands");
}

/// A store restored from before the move has the document where it was.
#[tokio::test]
async fn a_record_said_to_be_empty_is_in_doubt_again_once_a_restore_brings_a_document_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pool = db.pool();
    let (two, document, own) = nobodys(&svc).await;
    moves(&svc, two.ehr, &[document], Some(own))
        .await
        .expect("moved");
    empties(&svc, two.ehr).await.expect("it is empty");
    svc.settle_records_in_doubt().await.expect("settled");
    assert!(!told(&svc, own).await, "before");
    sqlx::query("UPDATE clinical.vo_head SET lifecycle_state = '532' WHERE vo_id = $1")
        .bind(document)
        .execute(&pool)
        .await
        .expect("it stands there again");

    svc.settle_records_in_doubt().await.expect("settled");

    assert!(told(&svc, own).await, "the doubt is open again");
    let refused = writes(&svc, two.ehr).await;
    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    let listed = svc.pmir_refused().await.expect("the list");
    assert_eq!(
        json!(listed.records_in_doubt).as_array().map(Vec::len),
        Some(1)
    );
}
