// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What changes beside a move out of a record two patients can be of (#8864): a
//! restriction and an attestation refuse the move, a version nobody read does not go, and
//! no document stands in a record that is said to be empty. No openEHR spec governs it: our
//! own design.

use std::cell::Cell;

use ferroehr::db::acquire::acquire;
use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::in_doubt::sorting::SortedRecord;
use serde_json::json;
use sqlx::Connection;
use uuid::Uuid;

use crate::fixtures::{composition, uv};
use crate::pmir_doubt_back::takes_back;
use crate::pmir_doubt_record::writes;
use crate::pmir_doubt_sorted::{empties, latest, moves, moves_read, nobodys, told};
use crate::pmir_person::consumer;

/// How many sessions wait for a lock in this database.
async fn waiting(pool: &sqlx::PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity \
          WHERE datname = current_database() AND cardinality(pg_blocking_pids(pid)) > 0",
    )
    .fetch_one(pool)
    .await
    .expect("who waits reads")
}

/// Moves the document while another transaction that ran `statement` on it, by the id `$1`,
/// is open, which commits once the move waits for it or is over.
async fn moved_beside(
    svc: &FerroEhrService,
    pool: &sqlx::PgPool,
    statements: &[&'static str],
) -> (Result<SortedRecord, ServiceError>, Uuid) {
    let (two, document, own) = nobodys(svc).await;
    let read = [latest(svc, two.ehr, document).await];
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
        while !over.get() && waiting(pool).await == 0 {
            tokio::task::yield_now().await;
        }
        other.commit().await.expect("the other act commits");
    };
    let moving = async {
        let moved = moves_read(svc, two.ehr, &read, Some(own), false).await;
        over.set(true);
        moved
    };
    let (moved, ()) = tokio::join!(moving, commit);
    (moved, document)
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
    let restricts = [
        "INSERT INTO clinical.restriction (ehr_id, vo_id, ground) \
         SELECT ehr_id, vo_id, 'gdpr-18-1-a' FROM clinical.vo_head WHERE vo_id = $1",
        "UPDATE clinical.ehr SET restricted_at = restricted_at \
          WHERE id = (SELECT ehr_id FROM clinical.vo_head WHERE vo_id = $1)",
    ];

    let (refused, document) = moved_beside(&svc, &pool, &restricts).await;

    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    assert!(stands(&pool, document).await, "it stays with it");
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
