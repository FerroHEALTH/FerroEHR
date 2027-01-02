// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A merge of the identity feed that waits for an administrator while one of its `PERSON`s is a
//! policy party, which the feed never writes (#8970).

use std::path::Path;

use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::service::demographic::identity_feed::approval::Waiting;
use ferroehr::service::demographic::identity_feed::operator::Decision;
use ferroehr::versioning::committer::with_committer;
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use crate::patient_index::NATIONAL;
use crate::pmir_apart::merges;
use crate::pmir_approval::approved;
use crate::pmir_left_out::Waits;
use crate::pmir_operator::{list, operator, retry};
use crate::pmir_person::{Patient, consumer, states};
use crate::pmir_refusals::apply;
use crate::pmir_signed_in::{carries, person, worked_in};
use crate::pmir_waiting::{Held, Pair, waiting};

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

    let other = Patient::registered(&held.svc).await;
    let other_person = person(&held.svc, &other, &[]).await;
    let [ben, eva] = held.pair.merge(&["NAT-EVA", "NAT-BEN"]);
    let beside = states(&other.pix, &["NAT-OTHER"], &[&other.pseudonym]);
    let listed = worked_in(&held.svc, "again", &[ben, eva, beside]).await;

    assert_waits(
        &held,
        &held.pair.eva.pix,
        (held.pair.eva_person, "NI NAT-EVA"),
    )
    .await;
    assert!(!listed.is_empty(), "what was left out is listed");
    assert_eq!(
        carries(&held.db, other_person).await,
        ["NI NAT-OTHER"],
        "the other patient of the message is worked in"
    );
}

/// Nobody decided the merge, so the number the Registry states for both finds no record of Eva.
#[tokio::test]
async fn the_survivor_gets_no_number_of_a_merge_a_policy_party_stands_in_the_way_of() {
    let held = Waits::withdrawn().await;
    policy_party(&held, held.pair.ben_person).await;

    let again = held.pair.merge(&["NAT-EVA", "NAT-BEN"]);
    worked_in(&held.svc, "again", &again).await;

    let hers = carries(&held.db, held.pair.eva_person).await;
    assert_eq!(
        hers,
        ["NI NAT-EVA"],
        "the number kept back for Ben is not hers"
    );
    assert_eq!(waiting(&held.db).await, 1, "and the merge waits");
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

/// The one merge that waits, as the administrator reads it.
async fn told(held: &Waits) -> Waiting {
    let mut told = with_committer(Some(operator()), held.svc.pmir_refused())
        .await
        .expect("the list reads")
        .waiting;
    assert_eq!(told.len(), 1, "one thing waits");
    told.remove(0)
}

#[tokio::test]
async fn the_list_and_the_refused_approval_name_the_policy_party_and_the_ways_out() {
    let held = Waits::withdrawn().await;
    let without = told(&held).await;
    policy_party(&held, held.pair.ben_person).await;

    let one = told(&held).await;
    let refused =
        with_committer(Some(operator()), held.svc.pmir_approve(one.id, &one.digest)).await;

    let Err(ServiceError::Conflict(said)) = refused else {
        panic!("the approval is refused: {refused:?}");
    };
    let named = format!("PERSON {} is a policy party", held.pair.ben_person);
    let said = said.to_string();
    for words in [
        named.as_str(),
        "undone at the Registry",
        "erase that PERSON",
    ] {
        assert!(said.contains(words), "{said}");
        assert!(one.otherwise.contains(words), "{}", one.otherwise);
    }
    assert!(!said.contains("another patient"), "no way out here: {said}");
    assert!(!without.otherwise.contains("policy party"), "not before");
    assert_eq!(apply(&held.svc).await, None, "nothing is stored to apply");
    assert_eq!(survivors(&held).await, [held.pair.eva.pix.as_str()]);
}

/// Another survivor is a way out when the policy party is the survivor's `PERSON` alone.
#[tokio::test]
async fn the_list_offers_another_survivor_only_when_that_helps() {
    let held = Waits::withdrawn().await;
    let (ben, eva) = (held.pair.ben_person, held.pair.eva_person);
    policy_party(&held, eva).await;

    let alone = told(&held).await.otherwise;
    policy_party(&held, ben).await;
    let both = told(&held).await.otherwise;

    assert!(
        alone.contains(&format!("PERSON {eva} is a policy party")),
        "{alone}"
    );
    assert!(alone.contains("another patient"), "{alone}");
    let named = format!("PERSON {ben} and PERSON {eva} are policy parties");
    assert!(both.contains(&named), "the merged patient's first: {both}");
    assert!(both.contains("erase one of them"), "{both}");
    assert!(!both.contains("another patient"), "{both}");
}

/// Ben's `PERSON` became a policy party while it still carried the number the Registry takes
/// back: the feed cannot take it off, so it stays closed, and Eva is worked in all the same.
#[tokio::test]
async fn a_withdrawn_number_on_a_policy_party_stays_closed_and_holds_up_no_survivor() {
    let held = Waits::new().await;
    policy_party(&held, held.pair.ben_person).await;
    worked_in(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    assert_eq!(held.asks().await, 1, "the Registry is asked once");

    let without = [held.eva(&["NAT-EVA", "NAT-NEW"])];
    worked_in(&held.svc, "new", &without).await;

    assert_eq!(
        carries(&held.db, held.pair.eva_person).await,
        ["NI NAT-EVA", "NI NAT-NEW"],
        "she is worked in"
    );
    assert_eq!(
        carries(&held.db, held.pair.ben_person).await,
        ["NI NAT-BEN", "login NAT-BEN"],
        "the feed writes no policy party"
    );
    assert_eq!(held.finds("NAT-BEN").await, None, "his number stays closed");
    assert_eq!(waiting(&held.db).await, 1, "the merge waits");
    let listed = list(&held.svc).await;
    assert!(!listed.is_empty(), "what was left out is listed");
    for message in listed {
        assert_eq!(message.reason, "protected-person", "{}", message.message_id);
        assert_eq!(message.left_out, ["policy-party"], "{}", message.message_id);
    }
    held.later().await;
    assert_eq!(held.asks().await, 0, "and is not asked over and over");
}

/// The Registry states the number it took back for Eva again, as a merge has it.
#[tokio::test]
async fn a_number_closed_on_a_policy_party_opens_when_the_registry_states_it_again() {
    let held = Waits::new().await;
    policy_party(&held, held.pair.ben_person).await;
    worked_in(&held.svc, "withdrawn", &[held.eva(&["NAT-EVA"])]).await;
    held.asks().await;
    assert_eq!(held.finds("NAT-BEN").await, None, "closed");

    let again = [held.eva(&["NAT-EVA", "NAT-BEN"])];
    worked_in(&held.svc, "again", &again).await;
    assert_eq!(held.asks().await, 1, "asked anew");

    assert_eq!(held.finds("NAT-BEN").await, Some(vec![held.pair.ben.ehr]));
    assert_eq!(waiting(&held.db).await, 1, "the merge waits");
}

/// Cara, whom no message named before, is known by the pseudonym on her `PERSON`. No message
/// gives it any more once the refused ones are settled.
#[tokio::test]
async fn a_moved_merge_leaves_the_list_when_the_new_survivor_is_erased() {
    let held = Waits::withdrawn().await;
    let cara = Patient::registered(&held.svc).await;
    let cara_person = person(&held.svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    policy_party(&held, cara_person).await;
    let [eva, _] = held.pair.apart();
    let both = [cara.pseudonym.as_str(), &held.pair.ben.pseudonym];
    let merge = [
        merges(&held.pair.ben.pix, &cara.pix),
        states(&cara.pix, &["NAT-CARA", "NAT-BEN"], &both),
        eva,
    ];
    worked_in(&held.svc, "another", &merge).await;
    assert_eq!(survivors(&held).await, [cara.pix.as_str()], "it moved");
    for message in list(&held.svc).await {
        let settled = held
            .svc
            .pmir_settle(&message.message_id, Decision::Discard, "looked at");
        with_committer(Some(operator()), settled)
            .await
            .expect("it is settled");
    }

    held.svc
        .physical_party_delete(VoId(cara_person))
        .await
        .expect("erased");

    assert_eq!(waiting(&held.db).await, 0);
}

#[tokio::test]
async fn a_merge_leaves_the_list_when_the_policy_party_in_it_is_erased() {
    let held = Waits::withdrawn().await;
    policy_party(&held, held.pair.ben_person).await;

    held.svc
        .physical_party_delete(VoId(held.pair.ben_person))
        .await
        .expect("erased");

    assert_eq!(waiting(&held.db).await, 0);
}

/// The merges a policy party stands in the way of, by the statement of the book as it is
/// printed there.
async fn by_the_book(db: &testkit::TestDb) -> Vec<(String, String, String)> {
    let page = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../website/book/src/installation/config-integrations.md");
    let page = std::fs::read_to_string(page).expect("the page reads");
    let statements: Vec<&str> = page
        .split("```sql\n")
        .skip(1)
        .filter_map(|rest| rest.split("```").next())
        .filter(|statement| statement.contains("'policy-party' = ANY"))
        .collect();
    let [statement] = statements.as_slice() else {
        panic!("the page prints the statement once");
    };
    let statement = statement.trim_end().trim_end_matches(';').to_owned();
    sqlx::query_as(AssertSqlSafe(statement))
        .fetch_all(&db.pool())
        .await
        .expect("the statement of the book runs")
}

/// An earlier candidate took the merge off the list, as the deleted row does here.
#[tokio::test]
async fn the_statement_of_the_book_finds_a_merge_that_left_the_list_undecided() {
    let held = Waits::withdrawn().await;
    policy_party(&held, held.pair.ben_person).await;
    let again = held.pair.merge(&["NAT-EVA", "NAT-BEN"]);
    worked_in(&held.svc, "again", &again).await;
    assert_eq!(by_the_book(&held.db).await, [], "while it waits");

    sqlx::query("DELETE FROM party.pmir_waiting")
        .execute(&held.db.pool())
        .await
        .expect("the wait goes");

    let found = by_the_book(&held.db).await;
    let [(message, merged, survivor)] = found.as_slice() else {
        panic!("one merge is found: {found:?}");
    };
    assert_eq!((merged, survivor), (&held.pair.ben.pix, &held.pair.eva.pix));
    retry(&held.svc, message).await.expect("it is retried");
    while apply(&held.svc).await.is_some() {}
    assert_eq!(waiting(&held.db).await, 0, "a retry lists it no more");
    assert_eq!(by_the_book(&held.db).await, found, "and it is found again");

    let discarded = held
        .svc
        .pmir_settle(message, Decision::Discard, "looked at");
    with_committer(Some(operator()), discarded)
        .await
        .expect("it is settled");
    assert_eq!(by_the_book(&held.db).await, [], "a settled one is gone");
}

/// The limit the book names: a merge nobody had to decide on is found as well.
#[tokio::test]
async fn the_statement_of_the_book_finds_a_merge_that_never_waited_too() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::Nothing)).await;
    sqlx::query("UPDATE party.vo_head SET policy_party_at = now() WHERE vo_id = $1")
        .bind(pair.ben_person)
        .execute(&db.pool())
        .await
        .expect("the mark is written");

    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    assert_eq!(waiting(&db).await, 0, "it never waited");
    let found: Vec<_> = by_the_book(&db).await;
    let pairs: Vec<_> = found.iter().map(|(_, from, to)| (from, to)).collect();
    assert_eq!(pairs, [(&pair.ben.pix, &pair.eva.pix)]);
    assert!(!list(&svc).await.is_empty(), "its message is listed");
}
