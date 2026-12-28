// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The other records of the person a record is about (#8330). Every name and date
//! is invented. No openEHR spec governs the read: our own design.

use ferroehr::ids::EhrId;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::storage::access_projection::EhrSubject;

use crate::fixtures::create_ehr_subject;
use crate::patient_fixtures::service;

/// A person with two EHRs, each under a record subject of their `PERSON`: each
/// names the other, and one under a restriction of processing (GDPR Art. 18)
/// is not told. Our own design (#8330).
#[tokio::test]
async fn each_record_of_a_person_names_the_other_unless_it_is_restricted() {
    let (db, svc) = service().await;
    let namespace = "urn:example:clinical";
    let ids = [uuid::Uuid::now_v7(), uuid::Uuid::now_v7()].map(|id| id.to_string());
    let declared = ids
        .each_ref()
        .map(|id| crate::patient_index::identifier(namespace, id, "PI"));
    let body = crate::patient_index::patient("Ada Voorbeeld", &[], &declared);
    let created = crate::policy_fixtures::create(
        &svc,
        ferroehr::service::demographic::types::PartyKind::Person,
        &body,
    )
    .await;
    created.expect("the PERSON commits");
    let subjects = ids
        .each_ref()
        .map(|id| SubjectRef::person(id.clone(), namespace.to_owned()));
    let named = [&ids[0], &ids[1]].map(|id| EhrSubject::new(namespace, id));
    let others = async |subject: usize, found: EhrId| {
        svc.other_ehrs_of_subject(&named[subject], Some(found))
            .await
            .expect("the other records read")
    };
    let one = create_ehr_subject(&svc, &subjects[0]).await;
    assert_eq!(others(0, one).await, [], "there is one record");
    let two = create_ehr_subject(&svc, &subjects[1]).await;
    assert_eq!(others(0, one).await, [two]);
    assert_eq!(others(1, two).await, [one]);
    svc.restrict_processing(two, None, "gdpr-18-1-d", None)
        .await
        .expect("the restriction is recorded");
    assert_eq!(others(0, one).await, [], "it is not told");
    sqlx::query("UPDATE party.vo_head SET restricted_at = now() WHERE kind = 'PERSON'")
        .execute(&db.pool())
        .await
        .expect("the PERSON is restricted");
    assert_eq!(others(1, two).await, [], "a restricted PERSON names none");
}
