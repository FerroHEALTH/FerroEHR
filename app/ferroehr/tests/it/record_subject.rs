// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom one record is about (#8277): the subject its `EHR_STATUS` names with
//! the card of the subject's `PERSON`, and the status's two flags. Every name
//! and date is invented. No openEHR spec governs the read: our own design.

use ferroehr::error::ServiceError;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::card::{PatientCard, Untold};
use ferroehr::service::ehr_index::types::SubjectRef;

use crate::fixtures::{create_ehr, create_ehr_subject, set_not_queryable};
use crate::patient_fixtures::{FEMALE, ehr_of, elsewhere, patient, service};
use crate::policy_fixtures::ADMIN;

#[tokio::test]
async fn a_record_names_its_subject_with_the_card() {
    let (_db, svc) = service().await;
    let ehr = ehr_of(&svc, &patient("Ada Voorbeeld", "1971-03-04", FEMALE)).await;
    ehr_of(&svc, &patient("Eva Ander", "1988-11-30", FEMALE)).await;
    let about = svc.record_subject(ehr).await.expect("the subject reads");
    assert_eq!(about.card.name.as_deref(), Some("Ada Voorbeeld"));
    assert_eq!(about.card.birth_date.as_deref(), Some("1971-03-04"));
    assert_eq!(about.card.sex.as_deref(), Some("Female"));
    assert!(about.person.is_some() && about.subject.is_some());
    assert!(about.is_queryable && about.is_modifiable);
    let shown = format!("{about:?}");
    assert!(!shown.contains("Ada"), "a log line names nobody: {shown}");
}

/// A `PERSON` of another template gives its name and no more: only the mapping
/// says where a date of birth and a sex are.
#[tokio::test]
async fn a_subject_of_another_template_is_named_alone() {
    let (_db, svc) = service().await;
    let ehr = ehr_of(&svc, &elsewhere(&[("Name", &["Eva Ander"])])).await;
    let about = svc.record_subject(ehr).await.expect("the subject reads");
    assert!(about.person.is_some(), "the PERSON is the subject's");
    let named = PatientCard {
        name: Some("Eva Ander".to_owned()),
        ..PatientCard::default()
    };
    assert_eq!(about.card, named);
}

/// The shipped patient template's earlier version is another template with the
/// same identity.
#[tokio::test]
async fn a_person_of_an_earlier_patient_template_is_named() {
    let (_db, svc) = service().await;
    let mut earlier = patient("Ada Voorbeeld", "1971-03-04", FEMALE);
    let archetype = serde_json::json!("openEHR-DEMOGRAPHIC-PERSON.patient.v2");
    earlier["archetype_details"]["archetype_id"]["value"] = archetype.clone();
    earlier["archetype_node_id"] = archetype;
    earlier["archetype_details"]["template_id"]["value"] =
        serde_json::json!("openEHR-DEMOGRAPHIC-PERSON.patient.v2.0.0");
    let ehr = ehr_of(&svc, &earlier).await;
    let about = svc.record_subject(ehr).await.expect("the subject reads");
    assert_eq!(about.card.name.as_deref(), Some("Ada Voorbeeld"));
}

/// A woman with a maiden name and, by its Dutch purpose, a legal one.
fn of_two_names() -> serde_json::Value {
    elsewhere(&[
        ("Meisjesnaam", &["Eva Proef"]),
        ("Wettelijke naam", &["Eva Ander"]),
    ])
}

/// Several names of which none is marked as the legal one: the read says so
/// and names nobody.
#[tokio::test]
async fn a_subject_of_several_names_is_told_as_such() {
    let (_db, svc) = service().await;
    let ehr = ehr_of(&svc, &of_two_names()).await;
    let about = svc.record_subject(ehr).await.expect("the subject reads");
    assert_eq!(about.card.name, None);
    assert_eq!(about.card.untold, Some(Untold::Several));
}

/// The purposes a deployment lists mark the legal name in its own language.
#[tokio::test]
async fn a_listed_dutch_purpose_marks_the_legal_name() {
    let (_db, svc) = service().await;
    let mut config = ferroehr::config::FerroEhrConfig::default();
    let section = config.authz.party_binding.patient.as_mut();
    section.expect("a patient mapping").legal_purposes = vec!["wettelijke naam".to_owned()];
    let sections = config.authz.party_binding.sections();
    let mapping = sections
        .binding_mapping(&[], ADMIN)
        .expect("the mapping compiles");
    let svc = svc.with_binding_mapping(mapping);
    let ehr = ehr_of(&svc, &of_two_names()).await;
    let about = svc.record_subject(ehr).await.expect("the subject reads");
    assert_eq!(about.card.name.as_deref(), Some("Eva Ander"));
    assert_eq!(about.card.untold, None);
}

#[tokio::test]
async fn a_subject_with_no_person_here_answers_with_its_reference_alone() {
    let (_db, svc) = service().await;
    let elsewhere = SubjectRef::person(
        "PSEUDO-4471-XQ".to_owned(),
        "urn:example:clinical".to_owned(),
    );
    let ehr = create_ehr_subject(&svc, &elsewhere).await;
    let about = svc.record_subject(ehr).await.expect("the subject reads");
    let subject = about.subject.expect("the status names a subject");
    assert_eq!(subject.namespace, "urn:example:clinical");
    assert_eq!(subject.id, "PSEUDO-4471-XQ");
    assert_eq!(about.person, None);
    assert_eq!(about.card, PatientCard::default());
}

#[tokio::test]
async fn a_record_of_an_unnamed_subject_answers_its_flags() {
    let (_db, svc) = service().await;
    let ehr = create_ehr(&svc).await;
    set_not_queryable(&svc, ehr).await;
    let about = svc.record_subject(ehr).await.expect("the subject reads");
    assert_eq!(about.subject, None);
    assert_eq!(about.card, PatientCard::default());
    assert!(!about.is_queryable && about.is_modifiable);
}

/// GDPR Art. 18: a record under a restriction of processing names nobody, as
/// the read of its `EHR_STATUS` refuses.
#[tokio::test]
async fn a_restricted_record_names_nobody() {
    let (_db, svc) = service().await;
    let ehr = ehr_of(&svc, &patient("Ada Voorbeeld", "1971-03-04", FEMALE)).await;
    svc.restrict_processing(ehr, None, "gdpr-18-1-d", None)
        .await
        .expect("the restriction is recorded");
    let refused = svc
        .record_subject(ehr)
        .await
        .expect_err("a restricted record is refused");
    assert!(
        matches!(refused, ServiceError::Restricted(_)),
        "{refused:?}"
    );
}

#[tokio::test]
async fn an_ehr_that_is_not_there_is_not_found() {
    let (_db, svc) = service().await;
    let refused = svc
        .record_subject(EhrId(uuid::Uuid::now_v7()))
        .await
        .expect_err("no such EHR");
    assert!(matches!(refused, ServiceError::NotFound(_)), "{refused:?}");
}

/// A person with two EHRs, each under a record subject of their `PERSON`: each
/// names the other, and one under a restriction of processing (GDPR Art. 18)
/// is not told. Our own design (#8330).
#[tokio::test]
async fn each_record_of_a_person_names_the_other_unless_it_is_restricted() {
    let (_db, svc) = service().await;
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
    let subjects = ids.map(|id| SubjectRef::person(id, namespace.to_owned()));
    let one = create_ehr_subject(&svc, &subjects[0]).await;
    let about = svc.record_subject(one).await.expect("the subject reads");
    assert_eq!(about.other_ehrs, Vec::<EhrId>::new(), "there is one record");
    let two = create_ehr_subject(&svc, &subjects[1]).await;
    for (ehr, other) in [(one, two), (two, one)] {
        let about = svc.record_subject(ehr).await.expect("the subject reads");
        assert_eq!(about.other_ehrs, [other]);
    }
    svc.restrict_processing(two, None, "gdpr-18-1-d", None)
        .await
        .expect("the restriction is recorded");
    let about = svc.record_subject(one).await.expect("the subject reads");
    assert_eq!(about.other_ehrs, Vec::<EhrId>::new(), "it is not told");
}
