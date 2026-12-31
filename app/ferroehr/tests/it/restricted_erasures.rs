// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A restriction of processing holds an erasure back until somebody lifts it: who asked
//! for it wants the data kept as they stand (GDPR Art. 18(1)(b) and (c), 18(2)). A replay
//! after a restore carries out an erasure that was done. No openEHR spec governs a
//! restriction or a physical deletion: our own design.

use ferroehr::db::acquire::acquire;
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::admin::existence::Existence;
use ferroehr::service::admin::recovery::Standing;
use sqlx::Connection as _;
use uuid::Uuid;

use crate::admin_fixture::repository;
use crate::fixtures::create_ehr;
use crate::journal_replay::begun;
use crate::recovery_replay::{erased, replayed_from_records};
use crate::restored_erasures::{journalled, plain, pool_of, restored};
use crate::withdrawals::Place;

const GROUND: &str = "gdpr-18-1-c";

async fn stands(svc: &FerroEhrService, ehrs: &[EhrId]) -> Vec<bool> {
    let known = svc.admin_ehr_existence(ehrs).await.expect("reads");
    known
        .iter()
        .map(|(_, how)| matches!(how, Existence::Exists))
        .collect()
}

/// What the `409` of `answer` says.
fn refused<T: std::fmt::Debug>(answer: Result<T, ServiceError>) -> String {
    match answer {
        Err(ServiceError::Conflict(refusal)) => refusal.message,
        other => panic!("a conflict: {other:?}"),
    }
}

/// The `EHR_STATUS` of `ehr`, which stands for any document in it.
async fn a_document_of(pool: &sqlx::PgPool, ehr: EhrId) -> VoId {
    let id: Uuid = sqlx::query_scalar("SELECT vo_id FROM clinical.vo_head WHERE ehr_id = $1")
        .bind(ehr.0)
        .fetch_one(pool)
        .await
        .expect("a document");
    VoId(id)
}

#[tokio::test]
async fn an_erasure_waits_for_a_restriction_on_the_ehr_or_a_document_in_it() {
    let (_db, pool, svc) = repository().await;
    for whole in [true, false] {
        let ehr = create_ehr(&svc).await;
        let of = if whole {
            None
        } else {
            Some(a_document_of(&pool, ehr).await)
        };
        svc.restrict_processing(ehr, of, GROUND, None)
            .await
            .expect("restricted");
        let said = refused(svc.admin_ehr_delete(ehr).await);
        for part in [&ehr.to_string(), "admin/restriction/lift"] {
            assert!(said.contains(part), "{said}");
        }
        assert_eq!(stands(&svc, &[ehr]).await, [true], "nothing is removed");
        svc.lift_restriction(ehr, of).await.expect("lifted");
        svc.admin_ehr_delete(ehr).await.expect("erased");
        assert_eq!(stands(&svc, &[ehr]).await, [false]);
    }
}

/// Every EHR is asked about before the first batch, also one a later batch has.
#[tokio::test]
async fn an_erasure_of_many_counts_the_restrictions_before_it_begins() {
    let (_db, pool, svc) = repository().await;
    let (free, whole, part) = (
        create_ehr(&svc).await,
        create_ehr(&svc).await,
        create_ehr(&svc).await,
    );
    let document = a_document_of(&pool, part).await;
    for (ehr, of) in [(whole, None), (part, Some(document))] {
        svc.restrict_processing(ehr, of, GROUND, None)
            .await
            .expect("restricted");
    }
    let mut named = vec![free];
    named.extend((0..200).map(|_| EhrId(Uuid::now_v7())));
    named.extend([whole, part]);
    for ids in [Some(named.as_slice()), None] {
        let said = refused(svc.admin_ehr_delete_all(ids).await);
        assert!(said.contains("2 restrictions"), "{said}");
        assert_eq!(stands(&svc, &[free, whole, part]).await, [true; 3]);
    }
    svc.lift_restriction(whole, None).await.expect("lifted");
    svc.lift_restriction(part, Some(document))
        .await
        .expect("lifted");
    assert_eq!(svc.admin_ehr_delete_all(None).await.expect("erased"), 3);
}

/// The database sets the restriction with the first batch, so it is in force once that one
/// is committed and was not when the erasure began.
#[tokio::test]
async fn an_erasure_of_many_stops_at_a_restriction_set_meanwhile_and_says_how_far_it_came() {
    let (_db, pool, svc) = repository().await;
    let (first, held) = (create_ehr(&svc).await, create_ehr(&svc).await);
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION clinical.test_restrict() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN INSERT INTO clinical.restriction (ehr_id, ground) VALUES ('{held}', '{GROUND}'); \
         RETURN NULL; END $$; \
         CREATE TRIGGER test_restrict AFTER INSERT ON clinical.ehr_deletion FOR EACH ROW \
         WHEN (NEW.ehr_id = '{first}') \
         EXECUTE FUNCTION clinical.test_restrict()"
    )))
    .execute(&pool)
    .await
    .expect("the restriction is prepared");
    // An id no EHR has is passed over, and fills the first batch of 128.
    let mut named = vec![first];
    named.extend((0..127).map(|_| EhrId(Uuid::now_v7())));
    named.push(held);
    let said = refused(svc.admin_ehr_delete_all(Some(&named)).await);
    assert!(said.contains("1 EHR was erased"), "{said}");
    assert!(said.contains(&held.to_string()), "{said}");
    assert_eq!(stands(&svc, &[first, held]).await, [false, true]);
}

/// A move into the EHR that is written while its erasure waits for it: the erasure had seen
/// none, so it asked for no restriction on the document and is refused.
#[tokio::test]
async fn an_erasure_does_not_pass_over_a_move_that_began_beside_it() {
    let (_db, pool, svc) = repository().await;
    let (from, to) = (create_ehr(&svc).await, create_ehr(&svc).await);
    let document = a_document_of(&pool, from).await;
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut beside = conn.begin().await.expect("a transaction");
    sqlx::query(
        "INSERT INTO clinical.undone_merge_decision (merge_id, ehr_id, vo_id, decision, \
                reason, decided_by, to_ehr_id, moved_from) \
         SELECT gen_random_uuid(), $1, $2, 'move', 'theirs', 'operator', e.id, 'a version' \
           FROM clinical.ehr e WHERE e.id = $3 FOR KEY SHARE",
    )
    .bind(from.0)
    .bind(document.0)
    .bind(to.0)
    .execute(&mut *beside)
    .await
    .expect("the move begins");
    let (answer, ()) = tokio::join!(svc.admin_ehr_delete(to), async {
        testkit::lock_waits::queued(&pool, 1)
            .await
            .expect("the erasure waits");
        beside.commit().await.expect("the move is written");
    });
    let said = refused(answer);
    assert!(said.contains("send it again"), "{said}");
    assert_eq!(stands(&svc, &[from, to]).await, [true; 2]);
}

/// The backup has the EHR under a restriction, which was lifted before it was erased.
#[tokio::test]
async fn a_replay_erases_an_ehr_the_backup_has_restricted() {
    let mut db = testkit::db().await.expect("testkit database");
    let place = Place::new();
    begun(&pool_of(&db, "clinical"), &place, "clinical").await;
    let svc = plain(&db);
    let ehr = create_ehr(&svc).await;
    svc.restrict_processing(ehr, None, GROUND, None)
        .await
        .expect("restricted");
    journalled(&db, &place, "clinical").await;
    drop(svc);
    let copy = db.backup().await.expect("a backup");
    let svc = plain(&db);
    svc.lift_restriction(ehr, None).await.expect("lifted");
    svc.admin_ehr_delete(ehr).await.expect("erased");
    journalled(&db, &place, "clinical").await;

    let done = restored(&copy, &place, "clinical").await;
    assert_eq!(done, [Standing::Done]);
    assert_eq!(stands(&plain(&copy), &[ehr]).await, [false]);
}

/// The same from the records of the audit repository.
#[tokio::test]
async fn a_replay_without_a_journal_erases_an_ehr_the_backup_has_restricted() {
    let (_db, _pool, svc) = repository().await;
    let ehr = create_ehr(&svc).await;
    svc.restrict_processing(ehr, None, GROUND, None)
        .await
        .expect("restricted");
    let records = [erased(jiff::Timestamp::now(), ehr)];
    let (_, applied) = Box::pin(replayed_from_records(&svc, &records)).await;
    let done: Vec<Standing> = applied.acts.iter().map(|act| act.standing).collect();
    assert_eq!(done, [Standing::Done], "{applied:?}");
    assert_eq!(stands(&svc, &[ehr]).await, [false]);
}
