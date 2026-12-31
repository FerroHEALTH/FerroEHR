// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity feed and the `PERSON` of a patient with a sign-in: their numbers follow
//! the Registry, and nobody's sign-in is written or taken off (#8867). PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use ihe_iti::pmir::server::notification::Notice;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::patient_index::{NATIONAL, identifier, patient};
use crate::pmir_apart::unknown;
use crate::pmir_operator::list;
use crate::pmir_person::{Patient, consumer, states, versions};
use crate::pmir_refusals::{OTHER, apply, fhir_patient, receive, trc};
use crate::policy_fixtures::create;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::types::PartyKind;

/// The issuer of the sign-ins.
pub(crate) const LOGIN: &str = "https://login.example";

/// The `PERSON` of `one` with `identifiers`, as an administrator writes it.
pub(crate) async fn person(
    svc: &FerroEhrService,
    one: &Patient,
    identifiers: &[(&str, &str, &str)],
) -> Uuid {
    let identifiers: Vec<_> = identifiers
        .iter()
        .map(|(issuer, id, kind)| identifier(issuer, id, kind))
        .collect();
    let own = identifier(CLINICAL, &one.pseudonym, "PI");
    let body = patient("Eva", &identifiers, &[own]);
    let (person, _) = create(svc, PartyKind::Person, &body)
        .await
        .expect("the patient commits");
    person.0
}

/// The identifiers `person` carries, as `type value`, sorted.
pub(crate) async fn carries(db: &testkit::TestDb, person: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT identifier_type || ' ' || value FROM party.binding_patient_identifier \
         WHERE holder_id = $1 ORDER BY (identifier_type || ' ' || value) COLLATE \"C\"",
    )
    .bind(person)
    .fetch_all(&db.pool())
    .await
    .expect("the identifiers read")
}

/// What the applier makes of `notices`, received as `id`, and the reasons listed after it.
pub(crate) async fn worked_in(svc: &FerroEhrService, id: &str, notices: &[Notice]) -> Vec<String> {
    receive(svc, id, notices).await;
    while apply(svc).await.is_some() {}
    list(svc).await.into_iter().map(|one| one.reason).collect()
}

#[tokio::test]
async fn a_number_is_added_beside_the_sign_in_and_the_user_name() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    let held = [(LOGIN, "sub-1", "login"), (LOGIN, "eva", "scim_user_name")];
    let own = person(&svc, &eva, &held).await;
    let notice = states(&eva.pix, &["NAT-1"], &[&eva.pseudonym]);

    let listed = worked_in(&svc, "first", &[notice]).await;

    assert_eq!(
        carries(&db, own).await,
        ["NI NAT-1", "login sub-1", "scim_user_name eva"]
    );
    assert_eq!(listed, Vec::<String>::new());
    assert_eq!(trc(&svc, NATIONAL, "NAT-1").await.len(), 1, "their record");
}

#[tokio::test]
async fn a_number_goes_and_a_sign_in_of_the_same_issuer_and_value_stays() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    let own = person(
        &svc,
        &eva,
        &[(NATIONAL, "77", "login"), (NATIONAL, "77", "NI")],
    )
    .await;
    let notice = states(&eva.pix, &["NAT-2"], &[&eva.pseudonym]);

    worked_in(&svc, "first", &[notice]).await;

    assert_eq!(carries(&db, own).await, ["NI NAT-2", "login 77"]);
}

#[tokio::test]
async fn a_number_is_added_beside_a_sign_in_of_the_same_issuer_and_value() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    let own = person(&svc, &eva, &[(NATIONAL, "77", "login")]).await;
    let notice = states(&eva.pix, &["77"], &[&eva.pseudonym]);

    worked_in(&svc, "first", &[notice]).await;

    assert_eq!(carries(&db, own).await, ["NI 77", "login 77"]);
}

#[tokio::test]
async fn a_domain_only_sign_ins_are_of_gives_a_number_no_type() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    person(&svc, &eva, &[(OTHER, "sub-1", "login")]).await;
    let ben = Patient::registered(&svc).await;
    let told = fhir_patient(&ben.pix, &[(OTHER, "sub-2"), (CLINICAL, &ben.pseudonym)]);

    let listed = worked_in(&svc, "first", &[Notice::Updated(Box::new(told))]).await;

    assert_eq!(listed, ["unknown-domain-type"]);
    let written: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM party.binding_patient_identifier WHERE value = 'sub-2'",
    )
    .fetch_one(&db.pool())
    .await
    .expect("the identifiers count");
    assert_eq!(written, 0, "no sign-in is made");
}

#[tokio::test]
async fn a_number_equal_to_a_sign_in_ties_no_patient_to_its_person() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    let own = person(&svc, &eva, &[(NATIONAL, "77", "login")]).await;
    let ben = unknown();

    worked_in(&svc, "first", &[states(&ben, &["77"], &[])]).await;

    let tied: Vec<Option<Uuid>> =
        sqlx::query_scalar("SELECT person_id FROM party.pmir_identity WHERE pix_id = $1")
            .bind(&ben)
            .fetch_all(&db.pool())
            .await
            .expect("the identity reads");
    assert_eq!(tied, [None], "another patient than the one who signs in");
    assert_eq!(carries(&db, own).await, ["login 77"]);
}

#[tokio::test]
async fn a_policy_party_stays_as_it_is_and_is_listed_by_kind() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    let own = person(&svc, &eva, &[(NATIONAL, "NAT-OLD", "NI")]).await;
    let known = states(&eva.pix, &["NAT-OLD"], &[&eva.pseudonym]);
    assert_eq!(
        worked_in(&svc, "known", &[known]).await,
        Vec::<String>::new()
    );
    sqlx::query("UPDATE party.vo_head SET policy_party_at = now() WHERE vo_id = $1")
        .bind(own)
        .execute(&db.pool())
        .await
        .expect("the mark is set");
    let ben = Patient::registered(&svc).await;
    let notices = [
        states(&eva.pix, &["NAT-NEW"], &[&eva.pseudonym]),
        states(&ben.pix, &["NAT-BEN"], &[&ben.pseudonym]),
    ];

    let listed = worked_in(&svc, "second", &notices).await;

    assert_eq!(listed, ["protected-person"]);
    assert_eq!(carries(&db, own).await, ["NI NAT-OLD"]);
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-BEN").await.len(),
        1,
        "the other one"
    );
    assert_eq!(
        trc(&svc, NATIONAL, "NAT-OLD").await,
        [],
        "split off, so closed"
    );
    let kinds: Vec<String> = sqlx::query_scalar(
        "SELECT unnest(left_out) FROM party.pmir_message WHERE state = 'refused'",
    )
    .fetch_all(&db.pool())
    .await
    .expect("the kinds read");
    assert_eq!(kinds, ["policy-party"]);
}

#[tokio::test]
async fn a_wrong_number_of_an_unnamed_domain_goes_and_the_sign_in_stays() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    let held = [
        (LOGIN, "sub-1", "login"),
        (OTHER, "WRONG", "MR"),
        (NATIONAL, "NAT-1", "NI"),
    ];
    let own = person(&svc, &eva, &held).await;
    assert_eq!(trc(&svc, OTHER, "WRONG").await.len(), 1, "before");
    let notice = states(&eva.pix, &["NAT-1"], &[&eva.pseudonym]);

    worked_in(&svc, "first", &[notice]).await;

    assert_eq!(carries(&db, own).await, ["NI NAT-1", "login sub-1"]);
    assert_eq!(trc(&svc, OTHER, "WRONG").await, []);
}

#[tokio::test]
async fn a_state_that_holds_already_writes_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    person(
        &svc,
        &eva,
        &[(LOGIN, "sub-1", "login"), (NATIONAL, "NAT-1", "NI")],
    )
    .await;
    let before = versions(&db).await;
    receive(
        &svc,
        "first",
        &[states(&eva.pix, &["NAT-1"], &[&eva.pseudonym])],
    )
    .await;

    assert_eq!(
        apply(&svc).await,
        Some(Applied::Applied("first".to_owned()))
    );

    assert_eq!(versions(&db).await, before);
}
