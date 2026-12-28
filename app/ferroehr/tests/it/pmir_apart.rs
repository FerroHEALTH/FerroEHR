// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two patients of the Registry never share a `PERSON`: an identifier opens the
//! record of the patient it is of, whatever `PERSON` carried it before, and where
//! an earlier release left two on one, neither opens it until an operator has
//! decided. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its
//! capabilities: the rules are our own design.

use ihe_iti::pmir::server::notification::Notice;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::{NATIONAL, sorted};
use crate::pmir_no_holder::{Known, applied, known};
use crate::pmir_refusals::{
    apply, consumer, fhir_patient, merged, national, patient_with_ehr, receive, refused, trc,
};
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::Refusal;

/// The Registry stating that the patient `pix` carries `nationals`.
fn states(pix: &str, nationals: &[&str]) -> Notice {
    Notice::Updated(Box::new(national(pix, nationals)))
}

/// The Registry stating that `gone` is merged into `survivor`.
fn merges(gone: &str, survivor: &str) -> Notice {
    Notice::Merged(Box::new(merged(gone, survivor)))
}

/// A `Patient.id` of a patient without a `PERSON` here.
fn unknown() -> String {
    Uuid::now_v7().to_string()
}

/// The EHRs the national identifier `nat` opens.
async fn opens(svc: &FerroEhrService, nat: &str) -> Vec<EhrId> {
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
/// carried it, and one it still holds refuses the message.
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
    assert_eq!(apply(&svc).await, Some(refused("held", Refusal::Contested)));
    assert_eq!(opens(&svc, "NAT-B").await, [ehr]);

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
    assert_eq!(apply(&svc).await, Some(refused("held", Refusal::Contested)));
    assert_eq!(opens(&svc, "NAT-S").await, [s.ehr]);
    assert_eq!(opens(&svc, "NAT-C").await, [c.ehr]);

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
    assert_eq!(apply(&svc).await, Some(refused("held", Refusal::Contested)));
    assert_eq!(opens(&svc, "NAT-A").await, [a.ehr]);
    assert_eq!(opens(&svc, "NAT-C").await, [c.ehr]);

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

/// The `PERSON`s that identities of different patients are bound to, each with the
/// Registry's ids of those identities: the statement the book gives an operator.
const TWO_ON_ONE: &str = "WITH RECURSIVE line (person_id, bound, pix_id, merged_into) AS ( \
       SELECT person_id, pix_id, pix_id, merged_into \
         FROM party.pmir_identity WHERE person_id IS NOT NULL \
       UNION ALL \
       SELECT line.person_id, line.bound, i.pix_id, i.merged_into \
         FROM line JOIN party.pmir_identity i ON i.pix_id = line.merged_into) \
     SELECT person_id, array_agg(bound ORDER BY bound) AS registry_ids \
       FROM line WHERE merged_into IS NULL \
      GROUP BY person_id HAVING count(DISTINCT pix_id) > 1";

/// Two patients bound to one `PERSON`, as an earlier release could leave them, are
/// found by the operator's statement and counted by the server. A message about
/// either closes the record to every identifier and is refused, until the one the
/// `PERSON` is not of is unbound.
#[tokio::test]
async fn two_patients_on_one_person_are_found_and_refused_until_one_is_unbound() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db, true).await;
    let ehr = patient_with_ehr(&svc, "B", &["NAT-B"]).await;
    let (a, b) = (unknown(), unknown());
    let known = [states(&b, &["NAT-B"]), states(&a, &["NAT-A"])];
    receive(&svc, "known", &known).await;
    applied(&svc).await;
    let shared = || async {
        let counted = svc.pmir_shared_persons().await.expect("they are counted");
        let found = sqlx::query_as::<_, (Uuid, Vec<String>)>(TWO_ON_ONE)
            .fetch_all(&db.pool())
            .await
            .expect("the statement runs");
        assert_eq!(usize::try_from(counted), Ok(found.len()));
        found
    };
    assert_eq!(shared().await, Vec::new(), "each has their own");

    sqlx::query(
        "UPDATE party.pmir_identity SET person_id = \
         (SELECT person_id FROM party.pmir_identity WHERE pix_id = $2) WHERE pix_id = $1",
    )
    .bind(&a)
    .bind(&b)
    .execute(&db.pool())
    .await
    .expect("the binding an earlier release made");
    let mut both = vec![a.clone(), b.clone()];
    both.sort();
    let found = shared().await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, both);

    for (id, notice) in [
        ("of-a", states(&a, &["NAT-A"])),
        ("of-b", states(&b, &["NAT-B"])),
    ] {
        receive(&svc, id, &[notice]).await;
        assert_eq!(apply(&svc).await, Some(refused(id, Refusal::Ambiguous)));
        for nat in ["NAT-A", "NAT-B"] {
            assert_eq!(opens(&svc, nat).await, Vec::<EhrId>::new(), "{nat}, {id}");
        }
    }

    sqlx::query("UPDATE party.pmir_identity SET person_id = NULL WHERE pix_id = $1")
        .bind(&a)
        .execute(&db.pool())
        .await
        .expect("the operator unbinds the other patient");
    for id in ["of-b", "of-a"] {
        crate::pmir_operator::retry(&svc, id)
            .await
            .expect("the message goes back to the queue");
        applied(&svc).await;
    }
    assert_eq!(shared().await, Vec::new());
    assert_eq!(opens(&svc, "NAT-A").await, Vec::<EhrId>::new());
    assert_eq!(opens(&svc, "NAT-B").await, [ehr]);
}
