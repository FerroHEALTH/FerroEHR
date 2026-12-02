// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fences of a write outside a request (#7002): where the party
//! domain has a database of its own, a write the service runs outside a
//! request copies the fences it raised into the clinical database before the
//! call returns, so no window opens for another replica's commit; a fence a
//! crash left is copied at boot; and nothing notifies a copier. No openEHR
//! spec governs the copies or their fences: our own design.

use std::sync::Arc;
use std::time::Duration;

use ferroehr::db::domain::{Domain, DomainPools};
use ferroehr::service::FerroEhrService;
use sqlx::PgPool;
use uuid::Uuid;

/// A service whose party domain has a database of its own, its fences
/// prepared.
async fn separate() -> (
    testkit::TestDb,
    testkit::TestDb,
    DomainPools,
    Arc<FerroEhrService>,
) {
    let clinical_db = testkit::db().await.expect("testkit database");
    let party_db = testkit::db().await.expect("testkit database");
    let pools = DomainPools {
        clinical: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Clinical),
        party: ferroehr::db::domain_pool_from(&party_db.pool(), Domain::Party),
        audit: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Audit),
    };
    let svc = Arc::new(FerroEhrService::new(&pools));
    svc.prepare_fences().await.expect("the fences prepare");
    (clinical_db, party_db, pools, svc)
}

/// The fences the party store has not copied.
async fn uncopied(party: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM access_fence_party WHERE copied < revision")
        .fetch_one(party)
        .await
        .expect("the uncopied fences")
}

/// The clinical fence of `member`, if the clinical database holds one.
async fn clinical_fence(svc: &FerroEhrService, clinical: &PgPool, member: Uuid) -> Option<i64> {
    let key = svc
        .grants()
        .load_fence()
        .await
        .expect("the key")
        .key
        .digest(member);
    sqlx::query_scalar("SELECT revision FROM access_fence WHERE key = $1")
        .bind(key)
        .fetch_optional(clinical)
        .await
        .expect("the fence")
}

/// A change of a binding row on `party` that raises `member`'s fence.
async fn change(party: &PgPool, member: Uuid) {
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(member)
        .execute(party)
        .await
        .expect("a change no request answered");
}

#[tokio::test]
async fn a_write_outside_a_request_copies_its_fences_before_it_returns() {
    let (_clinical_db, _party_db, pools, svc) = separate().await;
    let member = Uuid::now_v7();
    svc.copying_fences(change(&pools.party, member)).await;
    assert!(
        clinical_fence(&svc, &pools.clinical, member)
            .await
            .is_some(),
        "the clinical database holds the fence when the write returns, with no copier running"
    );
    assert_eq!(uncopied(&pools.party).await, 0, "and none is left to copy");
}

#[tokio::test]
async fn a_fence_a_crash_left_is_copied_at_boot() {
    let (_clinical_db, _party_db, pools, svc) = separate().await;
    let member = Uuid::now_v7();
    change(&pools.party, member).await;
    assert_eq!(
        clinical_fence(&svc, &pools.clinical, member).await,
        None,
        "a write that copied nothing leaves its fence in the party store"
    );
    svc.prepare_fences()
        .await
        .expect("the boot prepares the fences");
    assert!(
        clinical_fence(&svc, &pools.clinical, member)
            .await
            .is_some(),
        "the boot copies it"
    );
}

#[tokio::test]
async fn a_raise_notifies_no_one() {
    let (_clinical_db, _party_db, pools, svc) = separate().await;
    let mut heard = sqlx::postgres::PgListener::connect_with(&pools.party)
        .await
        .expect("a listener connects");
    heard
        .listen("ferroehr_access_fence")
        .await
        .expect("the listener listens");
    svc.copying_fences(change(&pools.party, Uuid::now_v7()))
        .await;
    let notified = tokio::time::timeout(Duration::from_millis(500), heard.try_recv()).await;
    assert!(
        notified.is_err(),
        "a raised fence notifies no one: {notified:?}"
    );
}

#[tokio::test]
async fn a_raise_that_rolls_back_changes_nothing() {
    let (_clinical_db, _party_db, pools, svc) = separate().await;
    let member = Uuid::now_v7();
    let mut conn = ferroehr::db::acquire::acquire(&pools.party)
        .await
        .expect("a connection");
    let mut tx = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("a transaction");
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(member)
        .execute(&mut *tx)
        .await
        .expect("a change that raises a fence");
    tx.rollback().await.expect("rolled back");
    drop(conn);
    svc.raise_fences().await.expect("the copy runs");
    assert_eq!(
        uncopied(&pools.party).await,
        0,
        "a rolled-back raise leaves no fence to copy"
    );
    assert_eq!(
        clinical_fence(&svc, &pools.clinical, member).await,
        None,
        "and raises none in the clinical database"
    );
}
