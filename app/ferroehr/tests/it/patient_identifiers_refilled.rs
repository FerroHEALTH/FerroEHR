// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient is found by their number after each way to a refill of the party
//! binding, and a store that lost the numbers says so and answers no look-up by one (#8881). No
//! specification governs the table: our own design.

use std::time::Duration;

use serde_json::Value;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::{create_ehr_subject, if_match, object};
use crate::party_binding_source::side_rows;
use crate::patient_index::{NATIONAL, PATIENT, identifier, patient, replica, revise};
use crate::policy_fixtures::{as_admin, create, delete};
use ferroehr::ids::EhrId;
use ferroehr::party_binding::BindingMapping;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::IndexError;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::service::version_update::WriteRequest;

/// The issuer of the patients' sign-ins.
const LOGIN: &str = "https://login.example";

/// The page that gives an operator the statement that shows the loss.
const UPGRADES: &str = include_str!("../../../../website/book/src/upgrades.md");

/// The rows of every side table, by table.
type Rows = Vec<(&'static str, Vec<String>)>;

/// A store with two patients who each have a number and a sign-in, the second
/// under a later version, and the EHR of the first.
struct Store {
    db: testkit::TestDb,
    svc: FerroEhrService,
    ehr: EhrId,
    pseudonym: String,
    written: Rows,
}

/// The patient `name` with the number `number`, a sign-in and `pseudonym`.
fn signed_in(name: &str, number: &str, login: &str, pseudonym: &str) -> Value {
    patient(
        name,
        &[
            identifier(NATIONAL, number, "NI"),
            identifier(LOGIN, login, "login"),
        ],
        &[identifier(CLINICAL, pseudonym, "PI")],
    )
}

impl Store {
    async fn new() -> Self {
        let db = testkit::db().await.expect("testkit database");
        let svc = replica(&db, EhrIndexProvider::Local).await;
        let pseudonym = Uuid::now_v7().to_string();
        create(
            &svc,
            PartyKind::Person,
            &signed_in(
                "A",
                "NAT-A",
                "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d",
                &pseudonym,
            ),
        )
        .await
        .expect("patient A commits");
        let ehr = create_ehr_subject(&svc, &SubjectRef::person(&pseudonym, CLINICAL)).await;
        let (login, other) = (
            "2b3c4d5e-6f7a-4b8c-9d0e-1f2a3b4c5d6e",
            Uuid::now_v7().to_string(),
        );
        let (second, uid) = create(
            &svc,
            PartyKind::Person,
            &signed_in("B", "NAT-OLD", login, &other),
        )
        .await
        .expect("patient B commits");
        revise(&svc, second, &uid, &signed_in("B", "NAT-B", login, &other)).await;
        let written = side_rows(&db.pool()).await;
        assert_eq!(
            numbers(&written).len(),
            4,
            "a number and a sign-in of each patient: {written:#?}"
        );
        Self {
            db,
            svc,
            ehr,
            pseudonym,
            written,
        }
    }

    /// Runs `statement` on the store.
    async fn run(&self, statement: &'static str) {
        sqlx::query(statement)
            .execute(&self.db.pool())
            .await
            .expect("the statement runs");
    }

    /// The EHRs patient A's number finds.
    async fn found(&self) -> Vec<EhrId> {
        self.svc
            .patient_ehrs(&SubjectRef::person("NAT-A", NATIONAL))
            .await
            .expect("the number resolves")
    }

    /// Asserts that the patient identifiers are those the commits wrote and that
    /// patient A is found by their number.
    async fn keeps_the_numbers(&self) {
        let now = side_rows(&self.db.pool()).await;
        assert_eq!(
            numbers(&now),
            numbers(&self.written),
            "the rows the commits wrote"
        );
        assert_eq!(
            self.found().await,
            [self.ehr],
            "the number finds the record"
        );
    }

    /// Empties the table as a refill by an earlier release candidate does, and looks for
    /// the loss as a start does.
    async fn loses_the_numbers(&self) {
        self.run("DELETE FROM party.binding_patient_identifier")
            .await;
        assert!(self.looks_for_a_loss().await, "the start sees the loss");
    }

    /// Whether a start sees that numbers are lost.
    async fn looks_for_a_loss(&self) -> bool {
        self.svc
            .look_for_missing_numbers()
            .await
            .expect("the store reads")
            .is_some()
    }
}

/// The patient identifier rows of `rows`.
fn numbers(rows: &Rows) -> &[String] {
    rows.iter()
        .find(|(table, _)| *table == "binding_patient_identifier")
        .map_or(&[], |(_, rows)| rows.as_slice())
}

#[tokio::test]
async fn the_refill_command_keeps_the_numbers() {
    let store = Box::pin(Store::new()).await;
    store
        .svc
        .refill_binding(Duration::ZERO)
        .await
        .expect("the refill runs");
    store.keeps_the_numbers().await;
    assert_eq!(side_rows(&store.db.pool()).await, store.written);
}

#[tokio::test]
async fn the_refill_of_the_table_alone_keeps_the_numbers() {
    let store = Box::pin(Store::new()).await;
    store
        .svc
        .refill_binding_table()
        .await
        .expect("the refill runs");
    store.keeps_the_numbers().await;
}

/// A mapping without a person names no sign-in, so the refill writes each identifier as a
/// number.
#[tokio::test]
async fn a_refill_under_a_mapping_of_the_patient_alone_keeps_the_numbers() {
    let mut store = Box::pin(Store::new()).await;
    let alone = BindingMapping::default()
        .with_patient(PATIENT, "/details[id2]/items[id3]")
        .expect("the path compiles");
    store.svc = store.svc.with_binding_mapping(alone);
    store
        .svc
        .refill_binding(Duration::ZERO)
        .await
        .expect("the refill runs");
    let written: Vec<String> = numbers(&store.written)
        .iter()
        .map(|row| row.replace("\"sign_in\": true", "\"sign_in\": false"))
        .collect();
    assert_eq!(numbers(&side_rows(&store.db.pool()).await), written);
    assert_eq!(store.found().await, [store.ehr]);
}

#[tokio::test]
async fn the_first_lease_of_a_store_keeps_the_numbers() {
    let store = Box::pin(Store::new()).await;
    store
        .svc
        .take_binding_lease(Uuid::now_v7())
        .await
        .expect("the lease is taken")
        .expect("the mapping derives rows");
    store.keeps_the_numbers().await;
}

#[tokio::test]
async fn the_first_start_without_a_grant_stamp_keeps_the_numbers() {
    let store = Box::pin(Store::new()).await;
    store.run("DELETE FROM party.binding_grant_stamp").await;
    store.svc.read_grants().await.expect("the grants read");
    store.keeps_the_numbers().await;
}

// The store that lost them.

/// A look-up by patient A's number, which the store cannot answer.
async fn unsure(svc: &FerroEhrService) {
    let found = svc
        .patient_ehrs(&SubjectRef::person("NAT-A", NATIONAL))
        .await;
    assert!(
        matches!(found, Err(IndexError::NumberUnsure)),
        "an error, and never nobody: {found:?}"
    );
}

#[tokio::test]
async fn a_store_that_lost_the_numbers_answers_no_look_up_until_the_refill() {
    let store = Box::pin(Store::new()).await;
    store.loses_the_numbers().await;
    unsure(&store.svc).await;
    let subject = store
        .svc
        .ehr_ids_for_person(&store.pseudonym, CLINICAL)
        .await
        .expect("the subject resolves");
    assert_eq!(subject, [store.ehr], "a record subject finds the record");

    store
        .svc
        .refill_binding(Duration::ZERO)
        .await
        .expect("the refill runs");
    assert!(!store.looks_for_a_loss().await, "the next start");
    store.keeps_the_numbers().await;
}

/// A commit after the loss writes the rows of one `PERSON`, so the table is not empty and
/// the rest is still missing.
#[tokio::test]
async fn a_loss_is_seen_beside_the_rows_of_a_later_commit() {
    let store = Box::pin(Store::new()).await;
    store
        .run(
            "DELETE FROM party.binding_patient_identifier b \
              USING party.binding_patient_identifier n \
              WHERE n.holder_id = b.holder_id AND n.value = 'NAT-A'",
        )
        .await;
    assert!(store.looks_for_a_loss().await);
    unsure(&store.svc).await;
}

#[tokio::test]
async fn a_store_that_holds_every_number_lost_none() {
    let store = Box::pin(Store::new()).await;
    let without = patient(
        "C",
        &[],
        &[identifier(CLINICAL, &Uuid::now_v7().to_string(), "PI")],
    );
    create(&store.svc, PartyKind::Person, &without)
        .await
        .expect("a patient without a number commits");
    assert!(!store.looks_for_a_loss().await);
    assert_eq!(store.found().await, [store.ehr]);
}

#[tokio::test]
async fn without_a_patient_template_no_number_is_missed() {
    let mut store = Box::pin(Store::new()).await;
    store.loses_the_numbers().await;
    store.svc = store.svc.with_binding_mapping(BindingMapping::default());
    assert!(!store.looks_for_a_loss().await);
}

/// A deleted, an inactive and a second `PERSON` with a number of another one have the rows
/// their commits wrote, and their numbers find what they found before.
#[tokio::test]
async fn a_refill_writes_for_every_state_what_its_commit_wrote() {
    let store = Box::pin(Store::new()).await;
    let numbered = |name: &str, number: &str| {
        let pseudonym = Uuid::now_v7().to_string();
        patient(
            name,
            &[identifier(NATIONAL, number, "NI")],
            &[identifier(CLINICAL, &pseudonym, "PI")],
        )
    };
    let commits = async |name: &str, number: &str| {
        create(&store.svc, PartyKind::Person, &numbered(name, number))
            .await
            .expect("the PERSON commits")
    };
    let (_, uid) = commits("C", "NAT-DELETED").await;
    delete(&store.svc, PartyKind::Person, &uid).await;
    for (name, number, first, state) in [
        ("D", "NAT-INACTIVE", "532", "800"),
        ("E", "NAT-ABANDONED", "553", "801"),
    ] {
        let mut write = WriteRequest::new(crate::typed_body::typed(&numbered(name, number)));
        write.lifecycle_state = Some(first.to_owned());
        let created = as_admin(Box::pin(store.svc.party_create(PartyKind::Person, write)))
            .await
            .expect("the PERSON commits");
        let uid = created.meta.as_ref().expect("a version").uid.clone();
        let mut write = WriteRequest::new(crate::typed_body::typed(&numbered(name, number)));
        write.lifecycle_state = Some(state.to_owned());
        write.preceding = Some(uid.parse().expect("an OBJECT_VERSION_ID"));
        let vo = uid.split("::").next().expect("the container").to_owned();
        as_admin(Box::pin(store.svc.party_update(
            PartyKind::Person,
            object(vo),
            if_match(&uid),
            write,
        )))
        .await
        .expect("the PERSON leaves");
    }
    commits("F", "NAT-TWICE").await;
    commits("G", "NAT-TWICE").await;
    let written = side_rows(&store.db.pool()).await;

    store.loses_the_numbers().await;
    store
        .svc
        .refill_binding(Duration::ZERO)
        .await
        .expect("the refill runs");
    assert!(!store.looks_for_a_loss().await);
    assert_eq!(
        numbers(&side_rows(&store.db.pool()).await),
        numbers(&written)
    );
    for number in ["NAT-DELETED", "NAT-INACTIVE", "NAT-ABANDONED", "NAT-TWICE"] {
        let found = store
            .svc
            .patient_ehrs(&SubjectRef::person(number, NATIONAL))
            .await
            .expect("the number resolves");
        assert_eq!(found, Vec::new(), "{number}");
    }
    assert_eq!(store.found().await, [store.ehr]);
}

/// A commit under way ends before the refill reads, so the refill never writes the rows of
/// an older version over those of a newer one.
#[tokio::test]
async fn a_refill_waits_for_a_commit_under_way() {
    let store = Box::pin(Store::new()).await;
    let pool = store.db.pool();
    let mut conn = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("a connection");
    let mut commit = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("a transaction");
    sqlx::query("LOCK TABLE party.vo_head IN ROW EXCLUSIVE MODE")
        .execute(&mut *commit)
        .await
        .expect("the lock a commit takes");
    let refill = store.svc.refill_binding(Duration::ZERO);
    let held = async {
        assert!(
            crate::erasure_beside_commit::wait(&pool, 1).await,
            "it waits"
        );
        commit.commit().await.expect("the commit ends");
    };
    let (refilled, ()) = tokio::join!(refill, held);
    refilled.expect("the refill runs");
    store.keeps_the_numbers().await;
}

/// The statement the upgrade page gives under `mark`.
fn on_the_page(mark: &str) -> &'static str {
    UPGRADES
        .split(mark)
        .nth(1)
        .and_then(|rest| rest.split("```").nth(1))
        .and_then(|block| block.strip_prefix("sql"))
        .expect("the page holds the statement")
        .trim()
        .trim_end_matches(';')
}

#[tokio::test]
async fn the_statement_of_the_upgrade_page_shows_the_loss() {
    let statement = on_the_page("<!-- patients-with-a-number -->");
    let store = Box::pin(Store::new()).await;
    let pool = store.db.pool();
    let counted = || async {
        sqlx::query_as::<_, (i64, i64)>(statement)
            .fetch_one(&pool)
            .await
            .expect("the statement runs")
    };
    assert_eq!(counted().await, (2, 2));
    store
        .run("DELETE FROM party.binding_patient_identifier")
        .await;
    assert_eq!(counted().await, (2, 0));
}

/// What the index moved to another patient during the loss is in two `PERSON`s, which a
/// store that was committed again in full does not see. The page's statement names them.
#[tokio::test]
async fn the_statement_of_the_upgrade_page_lists_a_number_of_two_persons() {
    let statement = on_the_page("<!-- a-number-of-two-persons -->");
    let store = Box::pin(Store::new()).await;
    let pool = store.db.pool();
    let listed = || async {
        sqlx::query_as::<_, (String, Vec<Uuid>)>(statement)
            .fetch_all(&pool)
            .await
            .expect("the statement runs")
    };
    assert_eq!(listed().await, [], "each number has one patient");
    let (third, _) = create(
        &store.svc,
        PartyKind::Person,
        &patient("C", &[identifier(NATIONAL, "NAT-A", "NI")], &[]),
    )
    .await
    .expect("patient C commits");
    let listed = listed().await;
    let [(issuer, persons)] = listed.as_slice() else {
        panic!("one number: {listed:?}");
    };
    assert_eq!(issuer, NATIONAL);
    assert_eq!(persons.len(), 2);
    assert!(persons.contains(&third.0), "{persons:?}");
}
