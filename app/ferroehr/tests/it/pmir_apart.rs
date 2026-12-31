// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two patients of the Registry never share a `PERSON`: an identifier opens the
//! record of the patient it is of, whatever `PERSON` carried it before. PMIR
//! 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: the
//! rules are our own design.

use ihe_iti::pmir::server::notification::Notice;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::{NATIONAL, identifier, patient, sorted};
use crate::pmir_no_holder::{Known, applied, known};
use crate::pmir_one_number::both;
use crate::pmir_refusals::{
    OTHER, apply, consumer, fhir_patient, merged, national, patient_with_ehr, receive, refused, trc,
};
use crate::pmir_registry::decided;
use crate::policy_fixtures::create;
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;
use ferroehr::service::demographic::types::PartyKind;

/// The Registry stating that the patient `pix` carries `nationals`.
pub(crate) fn states(pix: &str, nationals: &[&str]) -> Notice {
    Notice::Updated(Box::new(national(pix, nationals)))
}

/// The Registry stating that `gone` is merged into `survivor`.
pub(crate) fn merges(gone: &str, survivor: &str) -> Notice {
    Notice::Merged(Box::new(merged(gone, survivor)))
}

/// A `Patient.id` of a patient without a `PERSON` here.
pub(crate) fn unknown() -> String {
    Uuid::now_v7().to_string()
}

/// The EHRs the national identifier `nat` opens.
pub(crate) async fn opens(svc: &FerroEhrService, nat: &str) -> Vec<EhrId> {
    trc(svc, NATIONAL, nat).await
}

/// The patients of `names`, each with a `PERSON`, an EHR and the identifier
/// `NAT-<name>`, bound to their identities.
async fn bound<const N: usize>(svc: &FerroEhrService, names: [&str; N]) -> [Known; N] {
    let mut all = Vec::with_capacity(N);
    let mut notices = Vec::with_capacity(N);
    for name in names {
        let nat = format!("NAT-{name}");
        let patient = known(svc, name, &nat).await;
        notices.push(states(&patient.pix, &[&nat]));
        all.push(patient);
    }
    receive(svc, "bound", &notices).await;
    applied(svc).await;
    let Ok(all) = all.try_into() else {
        panic!("a patient for each name")
    };
    all
}

/// One `PERSON` with its EHR and one patient without: after their merge is
/// undone, the identifier of the patient without never reaches the record.
#[tokio::test]
async fn an_undone_merge_leaves_the_record_to_the_patient_it_is_of() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = patient_with_ehr(&svc, "B", &["NAT-B"]).await;
    let (a, b) = (unknown(), unknown());
    let nat = |pix: &str| if pix == a { "NAT-A" } else { "NAT-B" };
    // The patient with the PERSON survives, and then the one without; the undoing names
    // the survivor first, and then the merged one.
    for (at, (merging, survivor, survivor_first)) in [
        (&a, &b, true),
        (&b, &a, true),
        (&a, &b, false),
        (&b, &a, false),
    ]
    .into_iter()
    .enumerate()
    {
        let name = |step: &str| format!("{step}-{at}");
        receive(&svc, &name("known"), &[states(&b, &["NAT-B"])]).await;
        applied(&svc).await;
        let merge = [
            merges(merging, survivor),
            states(survivor, &["NAT-B", "NAT-A"]),
        ];
        receive(&svc, &name("merge"), &merge).await;
        applied(&svc).await;
        assert_eq!(opens(&svc, "NAT-A").await, [ehr], "one patient, turn {at}");

        let mut undo = [
            states(survivor, &[nat(survivor)]),
            states(merging, &[nat(merging)]),
        ];
        if !survivor_first {
            undo.reverse();
        }
        receive(&svc, &name("undo"), &undo).await;
        assert_eq!(
            opens(&svc, "NAT-A").await,
            Vec::<EhrId>::new(),
            "from receipt, turn {at}"
        );
        applied(&svc).await;
        receive(&svc, &name("later"), &[states(&a, &["NAT-A"])]).await;
        applied(&svc).await;
        assert_eq!(opens(&svc, "NAT-A").await, Vec::<EhrId>::new(), "turn {at}");
        assert_eq!(opens(&svc, "NAT-B").await, [ehr], "turn {at}");
    }
}

/// An identifier moved to a patient who has no `PERSON` leaves the one that
/// carried it, and one it still holds stays there.
#[tokio::test]
async fn an_identifier_moved_to_a_patient_without_a_person_does_not_take_the_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = patient_with_ehr(&svc, "B", &["NAT-B", "NAT-X"]).await;
    let (a, b) = (unknown(), unknown());
    receive(&svc, "known", &[states(&b, &["NAT-B", "NAT-X"])]).await;
    applied(&svc).await;

    receive(&svc, "held", &[states(&a, &["NAT-X"])]).await;
    assert_eq!(
        opens(&svc, "NAT-B").await,
        [ehr],
        "the receipt splits nothing off another patient's PERSON"
    );
    applied(&svc).await;
    for nat in ["NAT-B", "NAT-X"] {
        assert_eq!(opens(&svc, nat).await, [ehr], "{nat} is B's");
    }
    assert_eq!(both(&svc).await, [(Some(b.clone()), vec![a.clone()])]);

    let moved = [states(&a, &["NAT-X"]), states(&b, &["NAT-B"])];
    receive(&svc, "moved", &moved).await;
    applied(&svc).await;
    receive(&svc, "again", &[states(&a, &["NAT-X"])]).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-X").await, Vec::<EhrId>::new());
    assert_eq!(opens(&svc, "NAT-B").await, [ehr]);
}

/// The merged patient has no `PERSON`, and an identifier the survivor gets with
/// them is a third patient's: the third one's record stays theirs.
#[tokio::test]
async fn a_merged_patient_without_a_person_brings_no_record_of_a_third() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [s, c] = &bound(&svc, ["S", "C"]).await;
    let a = unknown();
    let merge = |survivor: &[&str]| [merges(&a, &s.pix), states(&s.pix, survivor)];
    receive(&svc, "held", &merge(&["NAT-S", "NAT-C"])).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-S").await, [s.ehr]);
    assert_eq!(opens(&svc, "NAT-C").await, [c.ehr]);
    assert_eq!(
        both(&svc).await,
        [(Some(c.pix.clone()), vec![s.pix.clone()])]
    );

    let [merged, survivor] = merge(&["NAT-S", "NAT-C"]);
    let given = [states(&c.pix, &["NAT-C2"]), merged, survivor];
    receive(&svc, "given", &given).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-S").await, [s.ehr]);
    assert_eq!(opens(&svc, "NAT-C").await, [s.ehr], "the number is S's now");
    assert_eq!(
        opens(&svc, "NAT-C2").await,
        [c.ehr],
        "the record is still C's"
    );
}

/// The survivor has no `PERSON`, and one of their identifiers is on a third
/// patient's: the merged patient's record does not go there.
#[tokio::test]
async fn a_survivor_without_a_person_takes_no_record_to_a_third() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, c] = &bound(&svc, ["A", "C"]).await;
    let s = unknown();
    let merge = |survivor: &[&str]| [merges(&a.pix, &s), states(&s, survivor)];
    receive(&svc, "held", &merge(&["NAT-A", "NAT-S", "NAT-C"])).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-A").await, [a.ehr]);
    assert_eq!(opens(&svc, "NAT-C").await, [c.ehr]);
    assert_eq!(both(&svc).await, [(Some(c.pix.clone()), vec![s.clone()])]);

    let [merged, survivor] = merge(&["NAT-A", "NAT-S", "NAT-C"]);
    let given = [states(&c.pix, &["NAT-C2"]), merged, survivor];
    receive(&svc, "given", &given).await;
    applied(&svc).await;
    for nat in ["NAT-A", "NAT-S", "NAT-C"] {
        assert_eq!(opens(&svc, nat).await, [a.ehr], "{nat}");
    }
    assert_eq!(
        opens(&svc, "NAT-C2").await,
        [c.ehr],
        "the record is still C's"
    );
}

/// A message that announces the survivor before the merge means what one that
/// names the merge first does.
#[tokio::test]
async fn a_survivor_announced_before_the_merge_keeps_the_merged_record() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a] = &bound(&svc, ["A"]).await;
    let s = unknown();
    let merge = [states(&s, &["NAT-A", "NAT-S"]), merges(&a.pix, &s)];
    receive(&svc, "merge", &merge).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-A").await, [a.ehr]);
    assert_eq!(opens(&svc, "NAT-S").await, [a.ehr]);
}

/// The middle of two merges has no `PERSON`: the undoing of the first gives the
/// record back from the last survivor.
#[tokio::test]
async fn a_record_that_passed_a_patient_without_a_person_goes_back() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, t] = &bound(&svc, ["A", "T"]).await;
    let s = unknown();
    let first = [merges(&a.pix, &s), states(&s, &["NAT-A", "NAT-S"])];
    receive(&svc, "first", &first).await;
    applied(&svc).await;
    let second = [
        merges(&s, &t.pix),
        states(&t.pix, &["NAT-A", "NAT-S", "NAT-T"]),
    ];
    receive(&svc, "second", &second).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-S").await, sorted(vec![a.ehr, t.ehr]));

    let undo = [
        states(&t.pix, &["NAT-S", "NAT-T"]),
        states(&a.pix, &["NAT-A"]),
    ];
    receive(&svc, "undo", &undo).await;
    assert_eq!(opens(&svc, "NAT-T").await, [t.ehr], "from receipt");
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-A").await, [a.ehr]);
    assert_eq!(opens(&svc, "NAT-S").await, [t.ehr]);
    assert_eq!(opens(&svc, "NAT-T").await, [t.ehr]);
}

/// A survivor without a `PERSON` has that of the merged patient. The record of a
/// second one merged into them is on it, so the first merge is not undone before
/// the second: nobody else could hold that record.
#[tokio::test]
async fn an_undoing_that_would_leave_a_third_record_behind_is_refused() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, x] = &bound(&svc, ["A", "X"]).await;
    let s = unknown();
    let first = [merges(&a.pix, &s), states(&s, &["NAT-A", "NAT-S"])];
    receive(&svc, "first", &first).await;
    applied(&svc).await;
    let second = [merges(&x.pix, &s), states(&s, &["NAT-A", "NAT-S", "NAT-X"])];
    receive(&svc, "second", &second).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-S").await, sorted(vec![a.ehr, x.ehr]));

    let undo = [states(&a.pix, &["NAT-A"]), states(&s, &["NAT-S", "NAT-X"])];
    receive(&svc, "undo", &undo).await;
    assert_eq!(apply(&svc).await, Some(refused("undo", Refusal::NoHolder)));
    for nat in ["NAT-A", "NAT-S", "NAT-X"] {
        assert!(
            !opens(&svc, nat).await.contains(&x.ehr),
            "{nat} does not open the record of X"
        );
    }
}

/// A pseudonym of a survivor who has only the merged patient's `PERSON` is not
/// declared there: it would stay with the merged patient after the undoing.
#[tokio::test]
async fn a_pseudonym_is_not_declared_on_the_person_of_a_merged_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = crate::pmir_person::consumer(&db).await;
    let [a] = &bound(&svc, ["A"]).await;
    let s = unknown();
    let merge = [merges(&a.pix, &s), states(&s, &["NAT-A", "NAT-S"])];
    receive(&svc, "merge", &merge).await;
    applied(&svc).await;
    let pseudonym = Uuid::now_v7().to_string();
    let named = Notice::Updated(Box::new(fhir_patient(
        &s,
        &[
            (NATIONAL, "NAT-A"),
            (NATIONAL, "NAT-S"),
            (CLINICAL, &pseudonym),
        ],
    )));
    receive(&svc, "named", &[named]).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("named", Refusal::PseudonymHeld))
    );
    assert_eq!(opens(&svc, "NAT-S").await, [a.ehr], "nothing changed");
}

/// The Registry's message names the patient taken out of a merge and not the one they
/// were merged into: their number leaves that record from the receipt on.
#[tokio::test]
async fn an_undoing_that_names_the_merged_patient_alone_takes_their_number_along() {
    for own in [true, false] {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db, true).await;
        let of_b = patient_with_ehr(&svc, "B", &["NAT-B"]).await;
        let of_a = if own {
            vec![patient_with_ehr(&svc, "A", &["NAT-A"]).await]
        } else {
            Vec::new()
        };
        let (a, b) = (unknown(), unknown());
        let apart = [states(&a, &["NAT-A"]), states(&b, &["NAT-B"])];
        receive(&svc, "known", &apart).await;
        applied(&svc).await;
        let merge = [merges(&a, &b), states(&b, &["NAT-A", "NAT-B"])];
        receive(&svc, "merge", &merge).await;
        applied(&svc).await;
        assert!(opens(&svc, "NAT-A").await.contains(&of_b), "own: {own}");

        let [alone, survivor] = apart;
        decided(&[survivor]);
        receive(&svc, "undo", &[alone]).await;
        assert_eq!(
            opens(&svc, "NAT-A").await,
            Vec::<EhrId>::new(),
            "from receipt, own: {own}"
        );
        applied(&svc).await;
        assert_eq!(opens(&svc, "NAT-A").await, of_a, "own: {own}");
        assert_eq!(opens(&svc, "NAT-B").await, [of_b], "own: {own}");
    }
}

/// A number moves to a patient without a `PERSON`, and the message leaves out who had
/// it: the Registry is asked for them, so nobody has to retry.
#[tokio::test]
async fn a_moved_identifier_is_worked_in_when_the_message_leaves_out_who_had_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = patient_with_ehr(&svc, "B", &["NAT-B", "NAT-X"]).await;
    let (a, b) = (unknown(), unknown());
    receive(&svc, "known", &[states(&b, &["NAT-B", "NAT-X"])]).await;
    applied(&svc).await;
    decided(&[states(&b, &["NAT-B"])]);
    receive(&svc, "moved", &[states(&a, &["NAT-X"])]).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-X").await, Vec::<EhrId>::new());
    assert_eq!(opens(&svc, "NAT-B").await, [ehr]);
}

/// A `PERSON` of a patient the feed never named carries two numbers, and the Registry
/// says that one of them is somebody else's: it is taken for neither, in either order
/// and when the message names one of the two alone.
#[tokio::test]
async fn a_person_nobody_was_tied_to_is_not_taken_when_it_may_be_another_patients() {
    for named in [["A", "B"].as_slice(), &["B", "A"], &["A"]] {
        let db = testkit::db().await.expect("testkit database");
        let svc = consumer(&db, true).await;
        let ehr = patient_with_ehr(&svc, "B", &["NAT-B", "NAT-X"]).await;
        assert_eq!(opens(&svc, "NAT-X").await, [ehr]);
        let (a, b) = (unknown(), unknown());
        let notices: Vec<Notice> = named
            .iter()
            .map(|name| match *name {
                "A" => states(&a, &["NAT-X"]),
                _ => states(&b, &["NAT-B"]),
            })
            .collect();
        receive(&svc, "first", &notices).await;
        decided(&[states(&b, &["NAT-B"])]);
        assert_eq!(
            opens(&svc, "NAT-X").await,
            Vec::<EhrId>::new(),
            "from receipt, {named:?}"
        );
        assert_eq!(
            apply(&svc).await,
            Some(refused("first", Refusal::Ambiguous)),
            "{named:?}"
        );
        for nat in ["NAT-B", "NAT-X"] {
            assert_eq!(
                opens(&svc, nat).await,
                Vec::<EhrId>::new(),
                "{nat}, {named:?}"
            );
        }
    }
}

/// The two numbers are of two domains, and the Registry gives them to two patients: the
/// `PERSON` is not both.
#[tokio::test]
async fn a_person_with_numbers_of_two_announced_patients_is_taken_for_neither() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let body = patient(
        "B",
        &[
            identifier(NATIONAL, "NAT-X", "NI"),
            identifier(OTHER, "OTHER-B", "MR"),
        ],
        &[],
    );
    create(&svc, PartyKind::Person, &body)
        .await
        .expect("the patient commits");
    let of_b = Notice::Updated(Box::new(fhir_patient(&unknown(), &[(OTHER, "OTHER-B")])));
    let both = [states(&unknown(), &["NAT-X"]), of_b];
    receive(&svc, "first", &both).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("first", Refusal::Ambiguous))
    );
    let tied: i64 =
        sqlx::query_scalar("SELECT count(*) FROM party.pmir_identity WHERE person_id IS NOT NULL")
            .fetch_one(&db.pool())
            .await
            .expect("the identities count");
    assert_eq!(tied, 0);
}

/// A and T are merged into S, who has no `PERSON`, and S into U. Once A is taken out,
/// S has none again: the record of T goes to nobody, least of all to A.
#[tokio::test]
async fn a_chain_undone_from_the_inside_gives_no_second_record_to_the_first_patient() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [a, t, u] = &bound(&svc, ["A", "T", "U"]).await;
    let s = unknown();
    let merge = async |id: &str, gone: &str, survivor: &str, nats: &[&str]| {
        receive(&svc, id, &[merges(gone, survivor), states(survivor, nats)]).await;
        applied(&svc).await;
    };
    merge("a", &a.pix, &s, &["NAT-A", "NAT-S"]).await;
    merge("t", &t.pix, &s, &["NAT-A", "NAT-S", "NAT-T"]).await;
    merge("s", &s, &u.pix, &["NAT-A", "NAT-S", "NAT-T", "NAT-U"]).await;
    let undo_a = [
        states(&a.pix, &["NAT-A"]),
        states(&u.pix, &["NAT-S", "NAT-T", "NAT-U"]),
    ];
    receive(&svc, "undo-a", &undo_a).await;
    applied(&svc).await;
    assert_eq!(opens(&svc, "NAT-A").await, [a.ehr]);

    let undo_s = [states(&s, &["NAT-S", "NAT-T"]), states(&u.pix, &["NAT-U"])];
    receive(&svc, "undo-s", &undo_s).await;
    assert_eq!(opens(&svc, "NAT-U").await, [u.ehr], "from receipt");
    assert_eq!(
        apply(&svc).await,
        Some(refused("undo-s", Refusal::NoHolder))
    );
    assert_eq!(opens(&svc, "NAT-A").await, [a.ehr]);
    assert_eq!(opens(&svc, "NAT-U").await, [u.ehr]);

    let undo_t = [
        states(&t.pix, &["NAT-T"]),
        states(&s, &["NAT-S"]),
        states(&u.pix, &["NAT-U"]),
    ];
    receive(&svc, "undo-t", &undo_t).await;
    applied(&svc).await;
    for (nat, known) in [("NAT-A", a), ("NAT-T", t), ("NAT-U", u)] {
        assert_eq!(opens(&svc, nat).await, [known.ehr], "{nat}");
    }
}

/// As before, with one more patient without a `PERSON` between S and the last
/// survivor.
#[tokio::test]
async fn a_chain_over_two_patients_without_a_person_leaves_no_record_behind_unseen() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let [first, second, last] = &bound(&svc, ["A", "T", "V"]).await;
    let (inner, outer) = (unknown(), unknown());
    for (id, gone, survivor, nats) in [
        ("a", &first.pix, &inner, ["NAT-A", "NAT-S"].as_slice()),
        ("t", &second.pix, &inner, &["NAT-A", "NAT-S", "NAT-T"]),
        ("s", &inner, &outer, &["NAT-A", "NAT-S", "NAT-T"]),
        (
            "u",
            &outer,
            &last.pix,
            &["NAT-A", "NAT-S", "NAT-T", "NAT-V"],
        ),
    ] {
        receive(&svc, id, &[merges(gone, survivor), states(survivor, nats)]).await;
        applied(&svc).await;
    }
    let undo_a = [
        states(&first.pix, &["NAT-A"]),
        states(&last.pix, &["NAT-S", "NAT-T", "NAT-V"]),
    ];
    receive(&svc, "undo-a", &undo_a).await;
    applied(&svc).await;
    let undo_s = [
        states(&inner, &["NAT-S", "NAT-T"]),
        states(&last.pix, &["NAT-V"]),
    ];
    receive(&svc, "undo-s", &undo_s).await;
    assert_eq!(
        opens(&svc, "NAT-V").await,
        [last.ehr],
        "from receipt T's record is not V's"
    );
    assert_eq!(
        apply(&svc).await,
        Some(refused("undo-s", Refusal::NoHolder))
    );
    assert_eq!(opens(&svc, "NAT-A").await, [first.ehr]);
    assert_eq!(opens(&svc, "NAT-V").await, [last.ehr]);
}

/// A patient was tied by a number alone to a `PERSON` that names another pseudonym:
/// theirs, announced later, is not written beside it.
#[tokio::test]
async fn a_later_pseudonym_is_not_declared_beside_another_ones() {
    let db = testkit::db().await.expect("testkit database");
    let svc = crate::pmir_person::consumer(&db).await;
    let ehr = patient_with_ehr(&svc, "B", &["NAT-B"]).await;
    let a = unknown();
    receive(&svc, "tied", &[states(&a, &["NAT-B"])]).await;
    applied(&svc).await;
    let pseudonym = Uuid::now_v7().to_string();
    let named = Notice::Updated(Box::new(fhir_patient(
        &a,
        &[(NATIONAL, "NAT-B"), (CLINICAL, &pseudonym)],
    )));
    receive(&svc, "named", &[named]).await;
    assert_eq!(
        apply(&svc).await,
        Some(refused("named", Refusal::PseudonymHeld))
    );
    let declared: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM party.binding_record_subject WHERE subject_id = $1",
    )
    .bind(&pseudonym)
    .fetch_one(&db.pool())
    .await
    .expect("the record subjects count");
    assert_eq!(declared, 0);
    assert_eq!(opens(&svc, "NAT-B").await, [ehr], "nothing changed");
}
