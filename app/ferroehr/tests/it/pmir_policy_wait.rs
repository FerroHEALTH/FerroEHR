// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A merge of the identity feed that waits for an administrator while one of its `PERSON`s is a
//! policy party, which the feed never writes (#8970).

use uuid::Uuid;

use crate::patient_index::NATIONAL;
use crate::pmir_apart::merges;
use crate::pmir_approval::approved;
use crate::pmir_left_out::Waits;
use crate::pmir_person::{Patient, states};
use crate::pmir_refusals::apply;
use crate::pmir_signed_in::{carries, person, worked_in};
use crate::pmir_waiting::waiting;

/// Marks `person` as a policy party, as the commit of a policy version of it does.
async fn policy_party(held: &Waits, person: Uuid) {
    let marked = sqlx::query("UPDATE party.vo_head SET policy_party_at = now() WHERE vo_id = $1")
        .bind(person)
        .execute(&held.db.pool())
        .await
        .expect("the mark is written");
    assert_eq!(marked.rows_affected(), 1, "the PERSON is there");
}

/// The survivor of each merge that waits.
async fn survivors(held: &Waits) -> Vec<String> {
    sqlx::query_scalar("SELECT survivor_pix FROM party.pmir_waiting WHERE survivor_pix IS NOT NULL")
        .fetch_all(&held.db.pool())
        .await
        .expect("the list reads")
}

/// Each number that is kept back for a merge that waits.
async fn kept_back(held: &Waits) -> Vec<String> {
    sqlx::query_scalar("SELECT value FROM party.pmir_left_out_number")
        .fetch_all(&held.db.pool())
        .await
        .expect("the numbers read")
}

/// Holds that Ben's merge into `survivor` waits with his number, which `other` has not.
async fn assert_waits(held: &Waits, survivor: &str, (other, has): (Uuid, &str)) {
    assert_eq!(survivors(held).await, [survivor], "the merge waits");
    assert_eq!(
        kept_back(held).await,
        ["NAT-BEN"],
        "his number is kept back"
    );
    assert_eq!(
        carries(&held.db, other).await,
        [has],
        "the survivor has it not"
    );
}

#[tokio::test]
async fn a_merge_waits_on_when_the_merged_patient_became_a_policy_party() {
    let held = Waits::withdrawn().await;
    policy_party(&held, held.pair.ben_person).await;

    let again = held.pair.merge(&["NAT-EVA", "NAT-BEN"]);
    let listed = worked_in(&held.svc, "again", &again).await;

    assert_waits(
        &held,
        &held.pair.eva.pix,
        (held.pair.eva_person, "NI NAT-EVA"),
    )
    .await;
    assert!(!listed.is_empty(), "what was left out is listed");
}

#[tokio::test]
async fn a_merge_waits_on_when_its_survivor_became_a_policy_party() {
    let held = Waits::withdrawn().await;
    policy_party(&held, held.pair.eva_person).await;

    worked_in(&held.svc, "again", &held.pair.merge(&["NAT-EVA"])).await;

    assert_waits(
        &held,
        &held.pair.eva.pix,
        (held.pair.eva_person, "NI NAT-EVA"),
    )
    .await;
}

/// The mark comes after the approval and before it is worked in.
#[tokio::test]
async fn an_approval_that_meets_a_policy_party_ends_nothing() {
    let held = Waits::withdrawn().await;
    approved(&held.svc).await;
    policy_party(&held, held.pair.ben_person).await;

    while apply(&held.svc).await.is_some() {}

    assert_waits(
        &held,
        &held.pair.eva.pix,
        (held.pair.eva_person, "NI NAT-EVA"),
    )
    .await;
}

#[tokio::test]
async fn a_merge_into_another_survivor_takes_its_place_with_a_policy_party_in_the_way() {
    let held = Waits::withdrawn().await;
    let cara = Patient::registered(&held.svc).await;
    let cara_person = person(&held.svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    let known = states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
    worked_in(&held.svc, "cara", &[known]).await;
    policy_party(&held, held.pair.ben_person).await;
    let [eva, _] = held.pair.apart();

    let both = [cara.pseudonym.as_str(), &held.pair.ben.pseudonym];
    let merge = [
        merges(&held.pair.ben.pix, &cara.pix),
        states(&cara.pix, &["NAT-CARA", "NAT-BEN"], &both),
        eva,
    ];
    worked_in(&held.svc, "another", &merge).await;

    assert_waits(&held, &cara.pix, (cara_person, "NI NAT-CARA")).await;
}

/// The guard: what the Registry took back waits for nobody, whoever became a policy party.
#[tokio::test]
async fn a_merge_the_registry_undid_leaves_the_list_with_a_policy_party_in_it() {
    let held = Waits::withdrawn().await;
    policy_party(&held, held.pair.ben_person).await;

    worked_in(&held.svc, "undone", &held.pair.apart()).await;

    assert_eq!(waiting(&held.db).await, 0);
    assert_eq!(kept_back(&held).await, Vec::<String>::new());
}
