// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What was decided last at the Registry holds, whichever message arrives last
//! (#8392): a merge and its undoing meet in every order two subscriptions, a wait, a
//! retry or a restart can give them. PMIR 1.6.0 §2:3.93 orders nothing beyond one
//! subscription: our own design.

use ihe_iti::pmir::server::notification::Notice;
use stub_server::MockServer;
use uuid::Uuid;

use crate::patient_index::{NATIONAL, sorted};
use crate::pmir_no_holder::{Known, announced, applied};
use crate::pmir_operator::retry;
use crate::pmir_refusals::{
    CLIENT, apply, consumer, merged, message, national, receive, refused, sender, trc,
};
use crate::pmir_registry::{decided, left_out};
use crate::policy_fixtures::{care_writer, granted};
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;

fn states(patient: &Known, values: &[&str]) -> Notice {
    Notice::Updated(Box::new(national(&patient.pix, values)))
}

/// The merge of the first into the second.
fn merging([a, b]: &[Known; 2]) -> [Notice; 2] {
    [
        Notice::Merged(Box::new(merged(&a.pix, &b.pix))),
        states(b, &["NAT-A", "NAT-B"]),
    ]
}

/// The undoing of that merge.
fn undoing([a, b]: &[Known; 2]) -> [Notice; 2] {
    [states(a, &["NAT-A"]), states(b, &["NAT-B"])]
}

/// Receives `notices` as the Registry decides them, under the id `id`, and applies
/// them.
async fn told(svc: &FerroEhrService, id: &str, notices: &[Notice]) {
    receive(svc, id, notices).await;
    applied(svc).await;
}

/// Receives `notices` of an earlier decision under the id `id`; the Registry stands
/// by `now`.
async fn late(svc: &FerroEhrService, id: &str, notices: &[Notice], now: &[Notice]) {
    receive(svc, id, notices).await;
    decided(now);
}

/// How many merges were applied, how many of them stand, and what stays split.
async fn counts(db: &testkit::TestDb) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM party.pmir_merge), \
                (SELECT count(*) FROM party.pmir_merge WHERE reverted_by IS NULL), \
                (SELECT count(*) FROM party.pmir_suppression)",
    )
    .fetch_one(&db.pool())
    .await
    .expect("the counts read")
}

/// How many versions the `PERSON`s have.
async fn versions(db: &testkit::TestDb) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM party.version WHERE kind = 'PERSON'")
        .fetch_one(&db.pool())
        .await
        .expect("the versions count")
}

/// The records a lookup of each of the two arrives at.
async fn reached(svc: &FerroEhrService) -> [Vec<EhrId>; 2] {
    [
        trc(svc, NATIONAL, "NAT-A").await,
        trc(svc, NATIONAL, "NAT-B").await,
    ]
}

fn apart([a, b]: &[Known; 2]) -> [Vec<EhrId>; 2] {
    [vec![a.ehr], vec![b.ehr]]
}

fn together(both: &[Known; 2]) -> [Vec<EhrId>; 2] {
    let records = sorted(both.iter().map(|known| known.ehr).collect());
    [records.clone(), records]
}

/// The second subscription is behind: its merge comes after the first one's undoing.
#[tokio::test]
async fn a_merge_that_arrives_after_its_undoing_changes_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    told(&svc, "merge", &merging(&both)).await;
    assert_eq!(reached(&svc).await, together(&both));
    told(&svc, "undoing", &undoing(&both)).await;
    let before = versions(&db).await;

    late(&svc, "merge-late", &merging(&both), &undoing(&both)).await;
    assert_eq!(reached(&svc).await, apart(&both), "from receipt");
    applied(&svc).await;
    assert_eq!(reached(&svc).await, apart(&both));
    told(&svc, "undoing-late", &undoing(&both)).await;
    assert_eq!(reached(&svc).await, apart(&both));
    assert_eq!(counts(&db).await, (1, 0, 0), "one merge, and it is undone");
    assert_eq!(versions(&db).await, before, "no PERSON is touched");
}

#[tokio::test]
async fn a_new_merge_of_the_same_two_applies_and_the_first_undoing_does_not_end_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    told(&svc, "merge", &merging(&both)).await;
    told(&svc, "undoing", &undoing(&both)).await;
    for id in ["merge-again", "merge-again-twice"] {
        told(&svc, id, &merging(&both)).await;
        assert_eq!(reached(&svc).await, together(&both), "{id}");
        assert_eq!(counts(&db).await, (2, 1, 0), "{id}: a second merge, once");
    }

    late(&svc, "undoing-late", &undoing(&both), &merging(&both)).await;
    applied(&svc).await;
    assert_eq!(reached(&svc).await, together(&both));
    assert_eq!(counts(&db).await, (2, 1, 0));
}

/// The first subscription never sent the merge, so nothing on record tells that it
/// was undone.
#[tokio::test]
async fn a_merge_first_heard_of_after_its_undoing_is_never_made() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    told(&svc, "undoing", &undoing(&both)).await;
    late(&svc, "merge-late", &merging(&both), &undoing(&both)).await;
    applied(&svc).await;
    assert_eq!(reached(&svc).await, apart(&both));
    assert_eq!(counts(&db).await, (0, 0, 0));
}

/// Both wait when the first is applied, on another replica than received them.
#[tokio::test]
async fn a_merge_undone_while_its_message_waited_is_never_made() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    receive(&svc, "merge", &merging(&both)).await;
    receive(&svc, "undoing", &undoing(&both)).await;
    let started_again = consumer(&db, false).await;
    applied(&started_again).await;
    assert_eq!(counts(&db).await, (0, 0, 0));
    applied(&started_again).await;
    assert_eq!(reached(&started_again).await, apart(&both));
    assert_eq!(counts(&db).await, (0, 0, 0));
}

/// An announcement of the survivor from while the merge stood names the other's
/// identifier.
#[tokio::test]
async fn a_late_announcement_of_the_survivor_takes_no_identifier() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    told(&svc, "merge", &merging(&both)).await;
    told(&svc, "undoing", &undoing(&both)).await;
    let survivor = [states(&both[1], &["NAT-A", "NAT-B"])];
    late(&svc, "survivor-late", &survivor, &undoing(&both)).await;
    applied(&svc).await;
    assert_eq!(reached(&svc).await, apart(&both));
}

/// A merge that was refused is retried after the Registry undid it; the undoing has
/// not arrived.
#[tokio::test]
async fn a_merge_retried_after_its_undoing_is_never_made() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, false).await;
    let both = announced(&svc).await;
    receive(&svc, "merge", &merging(&both)).await;
    assert_eq!(apply(&svc).await, Some(refused("merge", Refusal::Commit)));
    granted(&svc, CLIENT, &[care_writer()]).await;
    decided(&undoing(&both));
    retry(&svc, "merge").await.expect("the operator retries");
    applied(&svc).await;
    assert_eq!(reached(&svc).await, apart(&both));
    assert_eq!(counts(&db).await, (0, 0, 0));
    told(&svc, "undoing", &undoing(&both)).await;
    assert_eq!(reached(&svc).await, apart(&both));
}

/// While the Registry does not answer nothing is merged, and what an undoing splits
/// stays split.
#[tokio::test]
async fn a_message_waits_while_the_registry_does_not_answer() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let silent = MockServer::start().await;
    let silent = crate::pmir_subscription::subscription(&silent);
    let unanswered = async || {
        Box::pin(svc.pmir_apply_next(Uuid::now_v7(), &silent))
            .await
            .expect_err("a bare 404 says nothing about a patient");
    };
    receive(&svc, "merge", &merging(&both)).await;
    unanswered().await;
    assert_eq!(reached(&svc).await, apart(&both));
    applied(&svc).await;
    assert_eq!(reached(&svc).await, together(&both));

    receive(&svc, "undoing", &undoing(&both)).await;
    unanswered().await;
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-B").await,
        [both[1].ehr],
        "the split holds"
    );
    applied(&svc).await;
    assert_eq!(reached(&svc).await, apart(&both));
}

/// A Supplier may leave a merged patient out (PDQm 3.2.0 §2:3.78.4.3.3, Case 3). One
/// whose merge was undone is in use, so it is answered.
#[tokio::test]
async fn a_merged_patient_the_registry_leaves_out_is_merged_while_the_survivor_is_answered() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    receive(&svc, "nobody", &merging(&both)).await;
    left_out(&both[0].pix);
    left_out(&both[1].pix);
    assert_eq!(
        apply(&svc).await,
        Some(refused("nobody", Refusal::Unanswered))
    );
    assert_eq!(reached(&svc).await, apart(&both));

    receive(&svc, "merge", &merging(&both)).await;
    left_out(&both[0].pix);
    applied(&svc).await;
    assert_eq!(reached(&svc).await, together(&both));
    late(&svc, "undoing", &undoing(&both), &merging(&both)).await;
    left_out(&both[0].pix);
    assert_eq!(
        apply(&svc).await,
        Some(refused("undoing", Refusal::Unanswered)),
        "nothing says that the first is a patient again"
    );
}

/// An operator's retry on one replica may apply while another one, which asked the
/// Registry before it, still holds a later message.
#[tokio::test]
async fn an_answer_older_than_another_apply_is_not_used() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    receive(&svc, "merge", &merging(&both)).await;
    let applied_at = |by: &'static str| {
        let pool = db.pool();
        async move {
            sqlx::query(
                "UPDATE party.pmir_message SET settled_at = now() + $1::text::interval \
                 WHERE message_id = 'bind'",
            )
            .bind(by)
            .execute(&pool)
            .await
            .expect("the row is set");
        }
    };
    applied_at("1 minute").await;
    crate::pmir_registry::apply_next(&svc)
        .await
        .expect_err("the answer may be the older one");
    assert_eq!(reached(&svc).await, apart(&both));
    applied_at("-1 minute").await;
    applied(&svc).await;
    assert_eq!(reached(&svc).await, together(&both));
}

/// The same bytes sent again are answered and not stored, whatever came between.
#[tokio::test]
async fn a_merge_delivered_again_after_its_undoing_is_not_stored() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let both = announced(&svc).await;
    let merge = message("merge", &merging(&both));
    for stored in [true, false] {
        let received = svc
            .pmir_receive(
                &sender(),
                Some("application/fhir+json"),
                &merge,
                crate::pmir_refusals::FEED,
            )
            .await
            .expect("it is answered");
        assert_eq!(received.stored, stored);
        if stored {
            applied(&svc).await;
            told(&svc, "undoing", &undoing(&both)).await;
        }
    }
    assert_eq!(apply(&svc).await, None);
    assert_eq!(reached(&svc).await, apart(&both));
}
