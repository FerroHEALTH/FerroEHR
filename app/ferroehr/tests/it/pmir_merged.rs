// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The list of the merges that stand where a patient has a sign-in or a representation, for
//! an administrator (#8869). PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its
//! capabilities: our own design.

use crate::pmir_approval_shown::is_represented;
use crate::pmir_operator::operator;
use crate::pmir_person::consumer;
use crate::pmir_refusals::apply;
use crate::pmir_signed_in::worked_in;
use crate::pmir_waiting::{Held, Pair};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::merged::Standing;
use ferroehr::versioning::committer::with_committer;

/// The merges that stand, as they are listed for the administrator.
async fn standing(svc: &FerroEhrService) -> Vec<Standing> {
    with_committer(Some(operator()), svc.pmir_refused())
        .await
        .expect("the list reads")
        .standing_merges
}

/// The store holds the same after a merge an earlier candidate applied: it stands, nobody
/// approved it, and the survivor is represented.
#[tokio::test]
async fn a_merge_nobody_was_asked_about_is_listed_until_it_is_undone() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    pair.assert_merged(&db, &svc).await;
    assert_eq!(standing(&svc).await, [], "nobody signs in or represents");
    is_represented(&db, pair.eva_person).await;

    let listed = standing(&svc).await;

    let [one] = listed.as_slice() else {
        panic!("one merge stands");
    };
    assert_eq!(
        (one.message_id.as_str(), &one.approved_by),
        ("merge", &None)
    );
    assert_eq!(one.patient.person, pair.ben_person);
    assert_eq!(one.survivor.person, pair.eva_person);
    assert_eq!(one.ehr_ids, [pair.ben.ehr], "the record it moved");
    let representative = one.survivor.represented_by[0].to_string();
    assert!(one.since_the_merge[0].contains(&representative), "{one:?}");
    let text = serde_json::to_string(one).expect("the entry writes");
    for secret in ["NAT-EVA", "NAT-BEN", &pair.ben.pseudonym] {
        assert!(!text.contains(secret), "an identifier in {text}");
    }

    worked_in(&svc, "undone", &pair.apart()).await;
    assert_eq!(standing(&svc).await, [], "it no longer stands");
}

#[tokio::test]
async fn an_approved_merge_is_listed_with_who_approved_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    assert_eq!(standing(&svc).await, [], "it waits");
    let one = crate::pmir_approval_shown::shown(&svc).await;
    with_committer(Some(operator()), svc.pmir_approve(one.id, &one.digest))
        .await
        .expect("the approval is stored");
    apply(&svc).await;

    let listed = standing(&svc).await;

    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].approved_by, Some(operator().subject));
}
