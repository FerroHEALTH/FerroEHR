// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One number the Registry states for two patients at once. `FerroPIX` does so after a
//! steward takes a record out of a person when both records carry the number of an
//! authoritative domain (#8857). The number stays with the patient who has it here, whose
//! record it opens as before, and what else the message says of each holds. It goes to the
//! other one once the Registry states it for them alone. PMIR 1.6.0 §2:3.93.4.1.3
//! leaves the Consumer's handling to its capabilities: our own design.

use crate::fixtures::record_notices;
use crate::patient_index::NATIONAL;
use crate::pmir_apart::unknown;
use crate::pmir_doubt::{ASKED, Two, in_question};
use crate::pmir_no_holder::applied;
use crate::pmir_person::{consumer, states};
use crate::pmir_refusals::{receive, trc};
use ferroehr::ids::EhrId;

/// A steward takes the second patient out and nobody knows whose the pseudonym is. Both
/// still carry NAT-N.
#[tokio::test]
async fn a_pseudonym_in_question_is_closed_beside_a_number_of_both() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let two = Two::as_one(&svc).await;
    let one = states(&two.first, &["NAT-A", "NAT-B", "NAT-N"], &[&two.doubtful]);
    receive(&svc, "one-number", &[one]).await;
    applied(&svc).await;

    let apart = [
        states(&two.first, &["NAT-A", "NAT-N"], &[&two.of_first]),
        states(&two.second, &["NAT-B", "NAT-N"], &[&two.of_second]),
    ]
    .map(|notice| in_question(notice, &two.doubtful, ("open", ASKED)));
    receive(&svc, "aside", &apart).await;
    applied(&svc).await;

    assert_eq!(two.reached(&svc).await, [vec![], vec![]], "at neither");
    let record = record_notices(&svc, two.ehr).await;
    assert!(record.in_doubt_since.is_some(), "the record in doubt");
    for pseudonym in [&two.of_first, &two.of_second] {
        let subject = ferroehr::storage::access_projection::EhrSubject::new(
            crate::ehr_index_ihe::CLINICAL,
            pseudonym.as_str(),
        );
        let since = svc.doubt_without_a_record(&subject).await.expect("read");
        assert!(since.is_some(), "whoever finds no record is told");
    }
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, Vec::<EhrId>::new());
}

/// Two patients with a record each, and no pseudonym in question.
#[tokio::test]
async fn a_number_of_two_patients_stays_with_the_one_who_has_it() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let [a, b] = [unknown(), unknown()];
    let [of_a, of_b] = [unknown(), unknown()];
    let subject = |id: &str| {
        ferroehr::service::ehr_index::types::SubjectRef::person(id, crate::ehr_index_ihe::CLINICAL)
    };
    let first = crate::fixtures::create_ehr_subject(&svc, &subject(&of_a)).await;
    let second = crate::fixtures::create_ehr_subject(&svc, &subject(&of_b)).await;
    let alone = states(&a, &["NAT-A", "NAT-N"], &[&of_a]);
    receive(&svc, "first", &[alone]).await;
    applied(&svc).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, [first]);

    let both = states(&b, &["NAT-B", "NAT-N"], &[&of_b]);
    receive(&svc, "second", &[both]).await;
    applied(&svc).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, [first]);
    assert_eq!(trc(&svc, NATIONAL, "NAT-B").await, [second]);
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, [first], "as before");
    let told = record_notices(&svc, first).await.in_doubt_since;
    assert!(told.is_some(), "it can be the other one's");

    receive(&svc, "decided", &[states(&a, &["NAT-A"], &[&of_a])]).await;
    applied(&svc).await;
    assert_eq!(trc(&svc, NATIONAL, "NAT-N").await, [second], "the other's");
    assert_eq!(trc(&svc, NATIONAL, "NAT-A").await, [first]);
    let told = record_notices(&svc, first).await.in_doubt_since;
    assert!(told.is_none(), "one patient has it now");
}
