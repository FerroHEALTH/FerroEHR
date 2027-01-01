// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The list of the merges nobody confirmed and their confirmation (#8869): which merge a
//! refusal waits for, one confirmed as it was shown, and every one until a moment. PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling of a merge to its capabilities: our own design.

use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::pmir_operator::operator;
use crate::pmir_person::{Patient, states};
use crate::pmir_refusal_log::{assert_names_none, logged};
use crate::pmir_signed_in::worked_in;
use crate::pmir_unconfirmed::{
    Joined, confirm, kept, relative, represents, rewritten, signs_in, standing,
};
use crate::policy_fixtures::{as_admin, as_holding};
use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::party_binding::protect;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::confirmed::{Outcome, Which};
use ferroehr::service::demographic::identity_feed::merged::Standing;
use ferroehr::versioning::committer::with_committer;

/// The merges the administrator's list shows.
async fn listed(svc: &FerroEhrService) -> Vec<Standing> {
    with_committer(Some(operator()), svc.pmir_refused())
        .await
        .expect("the list reads")
        .standing_merges
}

/// A second pair beside the one of `joined`, merged and with a representative on the survivor,
/// so the list shows it whatever is refused; its merge.
async fn another_merged(joined: &Joined) -> Uuid {
    let svc = &joined.svc;
    let (dan, fay) = (
        Patient::registered(svc).await,
        Patient::registered(svc).await,
    );
    let known = [
        states(&dan.pix, &["NAT-DAN"], &[&dan.pseudonym]),
        states(&fay.pix, &["NAT-FAY"], &[&fay.pseudonym]),
    ];
    worked_in(svc, "two more", &known).await;
    let merge = [
        crate::pmir_apart::merges(&dan.pix, &fay.pix),
        states(
            &fay.pix,
            &["NAT-FAY", "NAT-DAN"],
            &[&fay.pseudonym, &dan.pseudonym],
        ),
    ];
    worked_in(svc, "another merge", &merge).await;
    let [_, another] = standing(&joined.db).await[..] else {
        panic!("two merges stand");
    };
    another
}

/// The survivor's `PERSON` of the merge `merge`.
async fn survivor(joined: &Joined, merge: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT survivor_person FROM party.pmir_merge WHERE id = $1")
        .bind(merge)
        .fetch_one(&joined.db.pool())
        .await
        .expect("the survivor reads")
}

#[tokio::test]
async fn the_merge_a_refusal_waits_for_is_first_on_the_list_and_counted() {
    let joined = Joined::new().await;
    let (db, svc) = (&joined.db, &joined.svc);
    let first = standing(db).await[0];
    let another = another_merged(&joined).await;
    crate::pmir_approval_shown::is_represented(db, joined.pair.eva_person).await;
    let before: Vec<Uuid> = listed(svc).await.iter().map(|one| one.id).collect();
    assert_eq!(before, [first], "nobody reaches the other one");
    assert_eq!(svc.pmir_waiting_count().await.expect("counts"), 0);

    kept(signs_in(db, svc, survivor(&joined, another).await, "sub-fay").await);

    let after = listed(svc).await;
    let ids: Vec<Uuid> = after.iter().map(|one| one.id).collect();
    assert_eq!(ids, [another, first], "the one somebody waits for first");
    assert!(after[0].refused_at.is_some());
    assert_eq!(after[1].refused_at, None);
    assert_eq!(svc.pmir_waiting_count().await.expect("counts"), 1);

    confirm(svc, Which::One(another)).await;
    assert_eq!(svc.pmir_waiting_count().await.expect("counts"), 0);
}

#[tokio::test]
async fn a_merge_whose_merged_person_was_erased_is_listed_and_confirmed() {
    let joined = Joined::new().await;
    let (db, svc, pair) = (&joined.db, &joined.svc, &joined.pair);
    let merge = standing(db).await[0];
    svc.physical_party_delete(VoId(pair.ben_person))
        .await
        .expect("erased");

    let text = kept(signs_in(db, svc, pair.eva_person, "sub-eva").await);

    assert!(text.contains(&merge.to_string()), "{text}");
    let listed = listed(svc).await;
    let [one] = listed.as_slice() else {
        panic!("one merge is listed: {listed:?}");
    };
    assert_eq!((one.id, one.patient.is_none()), (merge, true));
    confirm(svc, Which::One(merge)).await;
    signs_in(db, svc, pair.eva_person, "sub-eva")
        .await
        .expect("confirmed");
}

/// A late pseudonym of Ben, whose merge was confirmed without it, is taken to Eva as well.
#[tokio::test]
async fn a_confirmed_merge_that_grows_has_to_be_confirmed_again() {
    let joined = Joined::new().await;
    let (db, svc, pair) = (&joined.db, &joined.svc, &joined.pair);
    let merge = standing(db).await[0];
    confirm(svc, Which::One(merge)).await;
    let late = Patient::registered(svc).await;
    let declared = [late.pseudonym.clone()];
    as_admin(rewritten(
        db,
        svc,
        (pair.ben_person, "532"),
        (&[], &declared),
    ))
    .await
    .expect("Ben's PERSON declares it");
    let notice = states(
        &pair.eva.pix,
        &["NAT-EVA", "NAT-BEN"],
        &[&pair.eva.pseudonym, &pair.ben.pseudonym, &late.pseudonym],
    );
    worked_in(svc, "late", &[notice]).await;
    let moved: i32 =
        sqlx::query_scalar("SELECT jsonb_array_length(subjects) FROM party.pmir_merge")
            .fetch_one(&db.pool())
            .await
            .expect("the merge reads");
    assert_eq!(moved, 2, "the merge moved it too");

    let text = kept(signs_in(db, svc, pair.eva_person, "sub-eva").await);

    assert!(text.contains(&merge.to_string()), "{text}");
}

/// Who confirmed each merge and why, and whether it is known when.
async fn kept_with(joined: &Joined) -> Vec<(Option<String>, Option<String>, bool)> {
    sqlx::query_as(
        "SELECT confirmed_by, confirm_reason, confirmed_at IS NOT NULL FROM party.pmir_merge \
          ORDER BY applied_at, id",
    )
    .fetch_all(&joined.db.pool())
    .await
    .expect("the merges read")
}

/// When the merge `merge` was applied.
async fn applied_at(joined: &Joined, merge: Uuid) -> jiff::Timestamp {
    sqlx::query_scalar::<_, jiff_sqlx::Timestamp>(
        "SELECT applied_at FROM party.pmir_merge WHERE id = $1",
    )
    .bind(merge)
    .fetch_one(&joined.db.pool())
    .await
    .expect("the moment reads")
    .to_jiff()
}

#[tokio::test]
async fn every_merge_until_a_moment_is_confirmed_as_it_was_shown_or_none_is() {
    let joined = Joined::new().await;
    let svc = &joined.svc;
    let first = standing(&joined.db).await[0];
    let far = Which::Until("2999-01-01T00:00:00Z".parse().expect("a moment"));
    let shown = with_committer(Some(operator()), svc.pmir_to_confirm(far))
        .await
        .expect("they are shown");
    assert_eq!(shown.merges, 1);
    another_merged(&joined).await;

    let outdated = with_committer(
        Some(operator()),
        svc.pmir_confirm(far, &shown.digest, "checked in the index"),
    )
    .await
    .expect("it answers");

    let Outcome::Changed(now) = outdated else {
        panic!("{outdated:?}");
    };
    assert_eq!(now.merges, 2);
    let nobody = (None, None, false);
    assert_eq!(kept_with(&joined).await, [nobody.clone(), nobody.clone()]);

    let by_then = Which::Until(applied_at(&joined, first).await);
    confirm(svc, by_then).await;
    let somebody = (
        Some(operator().subject),
        Some("checked in the index".to_owned()),
        true,
    );
    assert_eq!(
        kept_with(&joined).await,
        [somebody.clone(), nobody],
        "the later one is not among them"
    );
    confirm(svc, far).await;
    assert_eq!(kept_with(&joined).await, [somebody.clone(), somebody]);
}

#[tokio::test]
async fn a_second_administrator_is_told_who_confirmed_it() {
    let joined = Joined::new().await;
    let svc = &joined.svc;
    let which = Which::One(standing(&joined.db).await[0]);
    let second = async {
        let shown = svc.pmir_to_confirm(which).await.expect("it is shown");
        confirm(svc, which).await;
        svc.pmir_confirm(which, &shown.digest, "checked as well")
            .await
    };
    let mut other = operator();
    other.subject = "second-operator".to_owned();

    let answer = with_committer(Some(other), second).await;

    let Err(ServiceError::Conflict(refused)) = answer else {
        panic!("{answer:?}");
    };
    let text = refused.to_string();
    assert!(text.contains(&operator().subject), "{text}");
    let [(by, _, _)] = &kept_with(&joined).await[..] else {
        panic!("one merge");
    };
    assert_eq!(by.as_deref(), Some(operator().subject.as_str()));
}

#[tokio::test]
async fn neither_an_answer_nor_the_log_nor_the_list_names_a_patient() {
    let joined = Joined::new().await;
    let (db, svc, pair) = (&joined.db, &joined.svc, &joined.pair);
    let mia = relative(svc).await;
    let proxy = || represents(svc, (mia, pair.eva_person), ("DELEGATEE", None));
    let acts = async {
        let administrator = kept(signs_in(db, svc, pair.eva_person, "sub-eva").await);
        let patient = kept(protect::patient(pair.eva_person, as_holding(&[], proxy())).await);
        let listed = serde_json::to_string(&listed(svc).await).expect("the list writes");
        assert!(listed.contains("refused_at"), "{listed}");
        let shown = with_committer(
            Some(operator()),
            svc.pmir_to_confirm(Which::One(standing(db).await[0])),
        )
        .await
        .expect("it is shown");
        confirm(svc, Which::One(standing(db).await[0])).await;
        let shown = serde_json::to_string(&shown).expect("it writes");
        [administrator, patient, listed, shown]
    };

    let (answers, log) = logged(acts).await;

    assert!(log.contains("are confirmed"), "{log}");
    let secrets = [
        "NAT-EVA",
        "NAT-BEN",
        "sub-eva",
        "Eva",
        CLINICAL,
        &pair.eva.pseudonym,
        &pair.ben.pseudonym,
    ];
    for text in answers.iter().chain([&log]) {
        assert_names_none(text, &secrets);
    }
}
