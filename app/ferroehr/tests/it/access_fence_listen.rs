// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fence copier's wake (#6983): a fence raised in a party
//! database of its own notifies the copier of every replica, which copies it
//! well inside the copier's safety bound; a fence raised while the listener
//! is down is copied once it connects; and a raise that rolls back wakes no
//! one and changes nothing. No openEHR spec governs the copies or their
//! fences: our own design.

use std::sync::Arc;
use std::time::Duration;

use ferroehr::db::domain::{Domain, DomainPools};
use ferroehr::policy_register::listen::Listeners;
use ferroehr::service::FerroEhrService;
use sqlx::PgPool;
use uuid::Uuid;

/// How long a woken copy may take: far inside the copier's bound of a minute,
/// so a copy within it was woken, not timed.
const WOKEN: Duration = Duration::from_secs(10);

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

/// Starts the copier's listener on the party database `party`.
async fn listen(svc: &FerroEhrService, party: &PgPool) {
    let listened = Arc::clone(svc.fence_listened());
    Listeners::on((*party.connect_options()).clone(), &[Arc::clone(&listened)]).spawn();
    assert!(
        listened.listening_within(WOKEN).await,
        "the copier's listener connects"
    );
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

/// Waits until the clinical database holds `member`'s fence, at most
/// [`WOKEN`]; its revision.
async fn copied_within(svc: &FerroEhrService, clinical: &PgPool, member: Uuid) -> Option<i64> {
    tokio::time::timeout(WOKEN, async {
        loop {
            if let Some(revision) = clinical_fence(svc, clinical, member).await {
                return revision;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .ok()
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
async fn a_raised_fence_wakes_the_copier_of_another_replica() {
    let (_clinical_db, _party_db, pools, svc) = separate().await;
    listen(&svc, &pools.party).await;
    let copier = svc.spawn_fence_copier();
    let settled = tokio::time::timeout(WOKEN, async {
        while uncopied(&pools.party).await > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(settled.is_ok(), "the copy the connect woke ends");
    let seen = svc.fence_listened().notifications();

    let member = Uuid::now_v7();
    change(&pools.party, member).await;
    let raised = copied_within(&svc, &pools.clinical, member).await;
    copier.abort();
    assert!(
        raised.is_some(),
        "the notification woke the copier, which copied the fence well inside its minute"
    );
    assert!(
        svc.fence_listened().notifications() > seen,
        "the raise notified the channel"
    );
}

#[tokio::test]
async fn a_fence_raised_while_the_listener_is_down_is_copied_when_it_connects() {
    let (_clinical_db, _party_db, pools, svc) = separate().await;
    let copier = svc.spawn_fence_copier();
    let member = Uuid::now_v7();
    change(&pools.party, member).await;
    assert_eq!(
        clinical_fence(&svc, &pools.clinical, member).await,
        None,
        "no listener heard the raise, and the copier waits its minute"
    );

    listen(&svc, &pools.party).await;
    let raised = copied_within(&svc, &pools.clinical, member).await;
    copier.abort();
    assert!(
        raised.is_some(),
        "the listener's connect woke the copier, which copied what it missed"
    );
}

#[tokio::test]
async fn a_raise_that_rolls_back_wakes_no_one_and_changes_nothing() {
    let (_clinical_db, _party_db, pools, svc) = separate().await;
    listen(&svc, &pools.party).await;
    let copier = svc.spawn_fence_copier();
    let settled = tokio::time::timeout(WOKEN, async {
        while uncopied(&pools.party).await > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(settled.is_ok(), "the copy the connect woke ends");
    let seen = svc.fence_listened().notifications();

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

    tokio::time::sleep(Duration::from_secs(2)).await;
    copier.abort();
    assert_eq!(
        svc.fence_listened().notifications(),
        seen,
        "a raise that rolled back notified no one"
    );
    assert_eq!(uncopied(&pools.party).await, 0, "and left no fence to copy");
    assert_eq!(
        clinical_fence(&svc, &pools.clinical, member).await,
        None,
        "and raised none in the clinical database"
    );
}
