// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who reads which record once an administrator approves a merge that waited, and once the
//! Registry undoes it (#8867), asked of the assembled router. PMIR 1.6.0 §2:3.93.4.1.3
//! leaves the Consumer's handling to its capabilities: our own design.

use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::approval::Decided;
use ferroehr::versioning::committer::{CommitterIdentity, with_committer};

use crate::pmir_signed_in_http::{Reader, World};

/// The administrator, as the `ferroehr` command names them.
fn operator() -> CommitterIdentity {
    CommitterIdentity {
        subject: "operator".to_owned(),
        id_type: "operator",
        issuer: None,
        local_issuer: ferroehr::service::DEFAULT_SYSTEM_ID.into(),
        client: Some("ops".to_owned()),
        person: false,
        party: None,
        representative: false,
        bound: None,
        system: false,
        agent: None,
        external: None,
    }
}

/// The administrator approves the one merge that waits, and it is worked in.
pub(crate) async fn approved(w: &World) {
    let listed = with_committer(Some(operator()), w.svc.pmir_refused())
        .await
        .expect("the list reads");
    let [one] = listed.waiting.as_slice() else {
        panic!("one merge waits");
    };
    let decided = with_committer(Some(operator()), w.svc.pmir_approve(one.id, &one.digest))
        .await
        .expect("the approval is stored");
    let Decided::Approved(approved) = decided else {
        panic!("it stands as it was shown");
    };
    let applied = w.applies().await;
    assert_eq!(applied, [Applied::Applied(approved.message_id)]);
}

#[tokio::test]
async fn an_approved_merge_opens_both_records_to_the_survivor_until_it_is_undone() {
    let w = World::known(Reader::Themself, Reader::Nobody).await;
    w.merges().await;
    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "waiting")
        .await;

    approved(&w).await;
    w.assert_reaches("eva", &[&w.eva, &w.ben], &[], "approved")
        .await;

    w.states_apart("undone").await;
    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "undone")
        .await;
}

#[tokio::test]
async fn an_approved_merge_opens_both_records_to_a_representative_until_it_is_undone() {
    let w = World::known(Reader::Representative, Reader::Nobody).await;
    w.merges().await;
    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "waiting")
        .await;

    approved(&w).await;
    w.assert_reaches("eva", &[&w.eva, &w.ben], &[], "approved")
        .await;

    w.states_apart("undone").await;
    w.assert_reaches("eva", &[&w.eva], &[&w.ben], "undone")
        .await;
}

/// The merged patient's sign-in stays on their own `PERSON`, which has no record while the
/// approved merge stands.
#[tokio::test]
async fn an_undone_merge_gives_the_merged_patient_their_own_record_back() {
    let w = World::known(Reader::Nobody, Reader::Themself).await;
    w.merges().await;

    approved(&w).await;
    w.assert_reaches("ben", &[], &[&w.eva, &w.ben], "approved")
        .await;

    w.states_apart("undone").await;
    w.assert_reaches("ben", &[&w.ben], &[&w.eva], "undone")
        .await;
}
