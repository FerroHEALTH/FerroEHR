// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity feed and the `PERSON` of a patient with a sign-in: their numbers follow
//! the Registry, and nobody's sign-in is written or taken off (#8867). PMIR 1.6.0
//! §2:3.93.4.1.3 leaves the Consumer's handling to its capabilities: our own design.

use ihe_iti::pmir::server::notification::Notice;
use uuid::Uuid;

use crate::caller_facts::as_client;
use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::{if_match, object};
use crate::patient_index::{NATIONAL, identifier, patient};
use crate::pmir_apart::unknown;
use crate::pmir_operator::list;
use crate::pmir_person::{Patient, consumer, states, versions};
use crate::pmir_refusals::{CLIENT, OTHER, apply, fhir_patient, receive, trc};
use crate::policy_fixtures::{as_admin, create};
use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::apply::Applied;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::version_update::WriteRequest;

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

/// The next version of the `PERSON` `vo` of `one` after `uid`, with `identifiers` and in
/// `state`.
async fn revised(
    svc: &FerroEhrService,
    (vo, uid): (VoId, &str),
    one: &Patient,
    (identifiers, state): (&[(&str, &str, &str)], &str),
) -> Result<(), ServiceError> {
    let identifiers: Vec<_> = identifiers
        .iter()
        .map(|(issuer, id, kind)| identifier(issuer, id, kind))
        .collect();
    let own = identifier(CLINICAL, &one.pseudonym, "PI");
    let body = patient("Eva", &identifiers, &[own]);
    let mut write = WriteRequest::new(crate::typed_body::typed(&body));
    write.lifecycle_state = Some(state.to_owned());
    write.preceding = Some(uid.parse().expect("an OBJECT_VERSION_ID"));
    Box::pin(svc.party_update(
        PartyKind::Person,
        object(vo.to_string()),
        if_match(uid),
        write,
    ))
    .await
    .map(|_| ())
}

#[tokio::test]
async fn the_feeds_client_writes_no_number_there_over_the_demographic_api() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    let own = identifier(CLINICAL, &eva.pseudonym, "PI");
    let login = identifier(LOGIN, "sub-1", "login");
    let (vo, uid) = create(&svc, PartyKind::Person, &patient("Eva", &[login], &[own]))
        .await
        .expect("the patient commits");
    let held = [(LOGIN, "sub-1", "login"), (NATIONAL, "NAT-1", "NI")];

    let written = as_client(
        &svc,
        CLIENT,
        revised(&svc, (vo, &uid), &eva, (&held, "532")),
    )
    .await;

    assert!(
        matches!(written, Err(ServiceError::Forbidden(_))),
        "{written:?}"
    );
    assert_eq!(carries(&db, vo.0).await, ["login sub-1"]);
}

#[tokio::test]
async fn a_deactivated_person_stays_deactivated() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let eva = Patient::registered(&svc).await;
    let own = identifier(CLINICAL, &eva.pseudonym, "PI");
    let login = identifier(LOGIN, "sub-1", "login");
    let (vo, uid) = create(&svc, PartyKind::Person, &patient("Eva", &[login], &[own]))
        .await
        .expect("the patient commits");
    let held = [(LOGIN, "sub-1", "login")];
    as_admin(revised(&svc, (vo, &uid), &eva, (&held, "800")))
        .await
        .expect("the PERSON is deactivated");

    worked_in(
        &svc,
        "first",
        &[states(&eva.pix, &["NAT-1"], &[&eva.pseudonym])],
    )
    .await;

    let state: String =
        sqlx::query_scalar("SELECT lifecycle_state FROM party.vo_head WHERE vo_id = $1")
            .bind(vo.0)
            .fetch_one(&db.pool())
            .await
            .expect("the state reads");
    assert_eq!(state, "800");
}

/// The fence of everyone, and those of the parties added up.
async fn fences(db: &testkit::TestDb) -> (i64, i64) {
    sqlx::query_as(
        "SELECT COALESCE(sum(revision) FILTER (WHERE party_id = $1), 0)::bigint, \
                COALESCE(sum(revision) FILTER (WHERE party_id <> $1), 0)::bigint \
           FROM party.access_fence_party",
    )
    .bind(Uuid::nil())
    .fetch_one(&db.pool())
    .await
    .expect("the fences read")
}

/// The first start after the upgrade says of each identifier whether it is a sign-in's, and
/// raises one fence for all of them; a later start raises none.
#[tokio::test]
async fn the_first_start_after_the_upgrade_raises_one_fence() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let lease = svc.take_binding_lease(Uuid::now_v7()).await;
    lease.expect("the earlier release filled the store");
    for (login, nat) in [("sub-1", "NAT-1"), ("sub-2", "NAT-2")] {
        let one = Patient::registered(&svc).await;
        person(
            &svc,
            &one,
            &[(LOGIN, login, "login"), (NATIONAL, nat, "NI")],
        )
        .await;
    }
    sqlx::query("UPDATE party.binding_patient_identifier SET sign_in = NULL")
        .execute(&db.pool())
        .await
        .expect("the store as it was");
    let before = fences(&db).await;

    let lease = svc.take_binding_lease(Uuid::now_v7()).await;
    lease.expect("the replica starts");

    let said: Vec<(String, Option<bool>)> = sqlx::query_as(
        "SELECT value, sign_in FROM party.binding_patient_identifier ORDER BY value",
    )
    .fetch_all(&db.pool())
    .await
    .expect("the identifiers read");
    let expected = [
        ("NAT-1", false),
        ("NAT-2", false),
        ("sub-1", true),
        ("sub-2", true),
    ]
    .map(|(value, sign_in)| (value.to_owned(), Some(sign_in)));
    assert_eq!(said, expected);
    let after = fences(&db).await;
    assert_eq!(after, (before.0 + 1, before.1), "one fence for all");

    let lease = svc.take_binding_lease(Uuid::now_v7()).await;
    lease.expect("another one starts");
    assert_eq!(fences(&db).await, after);
}

/// `database.statement_timeout` does not stop the first start after the upgrade, however long
/// the store makes its statement, and bounds every session of the pool again after it.
#[tokio::test]
async fn the_first_start_after_the_upgrade_outlives_the_statement_timeout() {
    let db = testkit::db().await.expect("testkit database");
    let svc = consumer(&db).await;
    let lease = svc.take_binding_lease(Uuid::now_v7()).await;
    lease.expect("the earlier release filled the store");
    let one = Patient::registered(&svc).await;
    person(&svc, &one, &[(LOGIN, "sub-1", "login")]).await;
    for statement in [
        "UPDATE party.binding_patient_identifier SET sign_in = NULL",
        "CREATE FUNCTION party.outlast() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
           PERFORM pg_sleep(2 * EXTRACT(EPOCH FROM current_setting('statement_timeout')::interval)); \
           RETURN NULL; END $$",
        "CREATE TRIGGER outlast BEFORE UPDATE ON party.binding_patient_identifier \
           FOR EACH STATEMENT EXECUTE FUNCTION party.outlast()",
    ] {
        sqlx::query(statement)
            .execute(&db.pool())
            .await
            .expect("a statement that outlasts the timeout it runs under");
    }
    let mut bounded = ferroehr::db::DbConfig::new(db.url());
    bounded.statement_timeout = ferrohealth_config::units::Duration::from_millis(12_345);
    let pools = ferroehr::db::connect_domains(&bounded)
        .await
        .expect("the pools of the new release");
    let upgraded = crate::policy_fixtures::granting(FerroEhrService::new(&pools)).await;

    let lease = upgraded.take_binding_lease(Uuid::now_v7()).await;
    lease.expect("the start runs to its end");

    let unsaid: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM party.binding_patient_identifier WHERE sign_in IS NULL",
    )
    .fetch_one(&db.pool())
    .await
    .expect("the identifiers read");
    assert_eq!(unsaid, 0, "each identifier is said");
    let mut sessions = Vec::new();
    for _ in 0..pools.party.size() {
        let mut session = ferroehr::db::acquire::acquire(&pools.party)
            .await
            .expect("a session of the pool");
        let timeout: String = sqlx::query_scalar("SHOW statement_timeout")
            .fetch_one(&mut *session)
            .await
            .expect("its timeout reads");
        assert_eq!(timeout, "12345ms", "the timeout stands again");
        sessions.push(session);
    }
    assert!(!sessions.is_empty(), "the start used a session");
}
