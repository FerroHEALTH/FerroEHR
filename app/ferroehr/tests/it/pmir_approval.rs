// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An administrator's decision on what waits of the identity feed (#8867): what they are
//! told before it, what the approval moves, and that nothing else approves. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use ihe_iti::pmir::server::notification::Notice;

use crate::patient_index::{NATIONAL, sorted};
use crate::pmir_apart::{merges, opens};
use crate::pmir_doubt::{ANSWERED, in_question};
use crate::pmir_operator::{list, operator, retry};
use crate::pmir_person::{Patient, consumer, states};
use crate::pmir_refusals::apply;
use crate::pmir_registry::decided;
use crate::pmir_signed_in::{carries, person, worked_in};
use crate::pmir_waiting::{Held, Pair, waiting};
use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::identity_feed::approval::{Decided, Waiting};
use ferroehr::service::demographic::identity_feed::config::IdentifierDomain;
use ferroehr::versioning::committer::with_committer;

/// What waits, as the administrator reads it.
async fn told(svc: &FerroEhrService) -> Vec<Waiting> {
    with_committer(Some(operator()), svc.pmir_refused())
        .await
        .expect("the list reads")
        .waiting
}

/// The administrator approves the one thing that waits; the message it is worked in as.
pub(crate) async fn approved(svc: &FerroEhrService) -> String {
    let told = told(svc).await;
    let [one] = told.as_slice() else {
        panic!("one thing waits");
    };
    let decided = with_committer(Some(operator()), svc.pmir_approve(one.id, &one.digest))
        .await
        .expect("the approval is stored");
    let Decided::Approved(approved) = decided else {
        panic!("it stands as it was shown");
    };
    approved.message_id
}

#[tokio::test]
async fn an_approved_merge_moves_and_its_undoing_needs_nobody() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::SignIn)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    let message = approved(&svc).await;
    assert_eq!(apply(&svc).await, Some(Applied::Applied(message.clone())));

    pair.assert_merged(&db, &svc).await;
    assert_eq!(waiting(&db).await, 0);
    let by: Option<String> =
        sqlx::query_scalar("SELECT decided_by FROM party.pmir_message WHERE message_id = $1")
            .bind(&message)
            .fetch_one(&db.pool())
            .await
            .expect("the approval reads");
    assert_eq!(by, Some(operator().subject), "who approved it is kept");

    let listed = worked_in(&svc, "undone", &pair.apart()).await;
    pair.assert_apart(&db, &svc).await;
    assert_eq!(listed, Vec::<String>::new());
}

#[tokio::test]
async fn the_administrator_is_told_whom_it_opens_a_record_for_and_whom_it_closes_one_to() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Represented, Held::SignIn)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    let told = told(&svc).await;
    let [one] = told.as_slice() else {
        panic!("one merge waits");
    };

    assert_eq!(one.reason, "merge-waits");
    assert_eq!(one.message_id, "merge");
    assert_eq!(one.patient.person, pair.ben_person);
    assert!(one.patient.signs_in);
    let survivor = one.survivor.as_ref().expect("the survivor");
    assert_eq!(survivor.person, pair.eva_person);
    assert_eq!(survivor.represented_by.len(), 1);
    assert_eq!(one.ehr_ids, [pair.ben.ehr], "the record that moves");
    let representative = survivor.represented_by[0].to_string();
    assert!(one.after_approval[0].contains(&representative), "opens");
    let ben = pair.ben_person.to_string();
    assert!(one.after_approval[1].contains(&ben), "closes");
    let text = serde_json::to_string(one).expect("the entry writes");
    for secret in ["NAT-EVA", "NAT-BEN", &pair.ben.pseudonym] {
        assert!(!text.contains(secret), "an identifier in {text}");
    }
    pair.assert_apart(&db, &svc).await;
    assert_eq!(waiting(&db).await, 1, "reading it approves nothing");
}

#[tokio::test]
async fn a_retry_approves_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    let refused = retry(&svc, "merge").await;

    assert!(
        matches!(refused, Err(ServiceError::Conflict(_))),
        "{refused:?}"
    );
    pair.assert_apart(&db, &svc).await;
    assert_eq!(waiting(&db).await, 1);
}

#[tokio::test]
async fn an_approval_moves_nothing_once_the_registry_states_the_two_apart() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let message = approved(&svc).await;
    decided(&pair.apart());

    assert_eq!(apply(&svc).await, Some(Applied::Applied(message)));

    pair.assert_apart(&db, &svc).await;
    assert_eq!(waiting(&db).await, 0);
}

#[tokio::test]
async fn an_approval_is_given_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let one = told(&svc).await.remove(0);
    approved(&svc).await;

    let again = with_committer(Some(operator()), svc.pmir_approve(one.id, &one.digest)).await;

    assert!(matches!(again, Err(ServiceError::Conflict(_))), "{again:?}");
}

#[tokio::test]
async fn an_approved_pseudonym_opens_the_record_it_names() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    let other = Patient::registered(&svc).await;
    let own = [pair.eva.pseudonym.as_str(), other.pseudonym.as_str()];
    let notice = states(&pair.eva.pix, &["NAT-EVA"], &own);
    worked_in(&svc, "second", &[notice]).await;
    let told = told(&svc).await;
    let [one] = told.as_slice() else {
        panic!("one pseudonym waits");
    };
    assert_eq!(one.reason, "pseudonym-waits");
    assert_eq!(one.ehr_ids, [other.ehr]);
    assert_eq!(opens(&svc, "NAT-EVA").await, [pair.eva.ehr], "before");

    let message = approved(&svc).await;
    assert_eq!(apply(&svc).await, Some(Applied::Applied(message)));

    assert_eq!(
        opens(&svc, "NAT-EVA").await,
        sorted(vec![pair.eva.ehr, other.ehr])
    );
    assert_eq!(waiting(&db).await, 0);
}

#[tokio::test]
async fn a_pseudonym_that_is_anothers_stays_closed_on_a_patient_with_a_sign_in() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    let ben = states(
        &pair.ben.pix,
        &["NAT-BEN"],
        &[&pair.ben.pseudonym, &pair.eva.pseudonym],
    );
    let notice = in_question(ben, &pair.eva.pseudonym, ("this-patient", ANSWERED));

    let listed = worked_in(&svc, "answer", &[notice]).await;

    assert_eq!(listed, ["protected-person"]);
    assert_eq!(list(&svc).await[0].left_out, ["pseudonym"]);
    assert_eq!(opens(&svc, "NAT-EVA").await, [], "closed");
    assert_eq!(opens(&svc, "NAT-BEN").await, [pair.ben.ehr], "their own");
}

#[tokio::test]
async fn a_domain_with_the_type_of_a_sign_in_is_named_and_none_of_its_numbers_written() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db)
        .await
        .with_pmir_identifier_domains(&[IdentifierDomain {
            system: NATIONAL.to_owned(),
            identifier_type: "login".to_owned(),
        }]);
    let eva = Patient::registered(&svc).await;
    let own = person(&svc, &eva, &[]).await;

    let listed = worked_in(
        &svc,
        "first",
        &[states(&eva.pix, &["NAT-1"], &[&eva.pseudonym])],
    )
    .await;

    assert_eq!(listed, ["protected-person"]);
    assert_eq!(list(&svc).await[0].left_out, ["sign-in"]);
    assert_eq!(carries(&db, own).await, Vec::<String>::new());
    let named: Vec<&str> = svc.pmir_sign_in_domains().into_iter().collect();
    assert_eq!(named, [NATIONAL], "what the start warns of");
}

/// The Registry merges `Eva`, whom Ben waits for, into the patient `cara`, who is stated
/// with every number and pseudonym of the three, as a Registry states a survivor.
pub(crate) fn merged_on(pair: &Pair, cara: &Patient) -> [Notice; 2] {
    [
        merges(&pair.eva.pix, &cara.pix),
        states(
            &cara.pix,
            &["NAT-CARA", "NAT-EVA", "NAT-BEN"],
            &[&cara.pseudonym, &pair.eva.pseudonym, &pair.ben.pseudonym],
        ),
    ]
}

/// The survivor of a merge that waits is merged on: nothing of the patient who waits moves
/// along, the approval says what to do, and what the Registry states next can be approved.
#[tokio::test]
async fn an_approval_whose_survivor_is_merged_on_is_refused_and_says_what_to_do() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    let cara = Patient::registered(&svc).await;
    person(&svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    let known = states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
    worked_in(&svc, "cara", &[known]).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    let listed = worked_in(&svc, "on", &merged_on(&pair, &cara)).await;

    let two = sorted(vec![cara.ehr, pair.eva.ehr]);
    assert_eq!(listed, Vec::<String>::new(), "Eva's merge is worked in");
    assert_eq!(opens(&svc, "NAT-EVA").await, two, "by Eva's");
    assert_eq!(opens(&svc, "NAT-BEN").await, [pair.ben.ehr], "by Ben's");
    let told = told(&svc).await;
    let [one] = told.as_slice() else {
        panic!("one thing waits");
    };
    let refused = with_committer(Some(operator()), svc.pmir_approve(one.id, &one.digest)).await;
    let Err(ServiceError::Conflict(said)) = refused else {
        panic!("the approval is refused: {refused:?}");
    };
    let said = said.to_string();
    for words in [
        format!("merged {} into {}", pair.eva.pix, cara.pix),
        format!(
            "Have the Registry state that {} is merged into {}",
            pair.ben.pix, cara.pix
        ),
    ] {
        assert!(said.contains(&words), "{said}");
    }
    assert_eq!(
        opens(&svc, "NAT-BEN").await,
        [pair.ben.ehr],
        "nothing moved"
    );
    assert_eq!(apply(&svc).await, None, "and nothing is stored to apply");

    let [_, all] = merged_on(&pair, &cara);
    worked_in(&svc, "ben", &[merges(&pair.ben.pix, &cara.pix), all]).await;
    assert_eq!(opens(&svc, "NAT-BEN").await, [pair.ben.ehr], "it waits");
    let message = approved(&svc).await;
    assert_eq!(apply(&svc).await, Some(Applied::Applied(message)));
    let three = sorted(vec![cara.ehr, pair.eva.ehr, pair.ben.ehr]);
    assert_eq!(opens(&svc, "NAT-BEN").await, three);
    assert_eq!(waiting(&db).await, 0);
}

/// Ben waits for Eva, who has a sign-in and waits for a third: neither's number moves.
#[tokio::test]
async fn a_patient_who_waits_for_one_who_waits_keeps_their_number() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::SignIn, Held::Nothing)).await;
    let cara = Patient::registered(&svc).await;
    person(&svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    let known = states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
    worked_in(&svc, "cara", &[known]).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;

    let listed = worked_in(&svc, "on", &merged_on(&pair, &cara)).await;

    pair.assert_apart(&db, &svc).await;
    assert_eq!(opens(&svc, "NAT-CARA").await, [cara.ehr]);
    assert_eq!(listed, Vec::<String>::new());
    assert_eq!(waiting(&db).await, 2);
}

/// The third patient is stated with Ben's number and without his pseudonym: the number
/// stays with Ben, who waits.
#[tokio::test]
async fn a_number_stays_with_who_waits_when_the_survivor_is_merged_on() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let pair = Pair::known(&db, &svc, (Held::Nothing, Held::SignIn)).await;
    let cara = Patient::registered(&svc).await;
    person(&svc, &cara, &[(NATIONAL, "NAT-CARA", "NI")]).await;
    let known = states(&cara.pix, &["NAT-CARA"], &[&cara.pseudonym]);
    worked_in(&svc, "cara", &[known]).await;
    worked_in(&svc, "merge", &pair.merge(&["NAT-EVA", "NAT-BEN"])).await;
    let stated = states(
        &cara.pix,
        &["NAT-CARA", "NAT-EVA", "NAT-BEN"],
        &[&cara.pseudonym, &pair.eva.pseudonym],
    );

    let on = [merges(&pair.eva.pix, &cara.pix), stated];
    let listed = worked_in(&svc, "on", &on).await;

    let ben = carries(&db, pair.ben_person).await;
    assert_eq!(ben, ["NI NAT-BEN", "login NAT-BEN"], "his number");
    assert_eq!(opens(&svc, "NAT-BEN").await, [pair.ben.ehr], "by Ben's");
    assert_eq!(listed, Vec::<String>::new());
}
