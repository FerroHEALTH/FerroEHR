// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient is found by their number after each way to a refill of the party
//! binding, and a store that lost the numbers gets them back (#8881). No
//! specification governs the table: our own design.

use std::time::Duration;

use serde_json::Value;
use uuid::Uuid;

use crate::ehr_index_ihe::CLINICAL;
use crate::fixtures::create_ehr_subject;
use crate::party_binding_source::side_rows;
use crate::patient_index::{NATIONAL, PATIENT, identifier, patient, replica, revise};
use crate::policy_fixtures::create;
use ferroehr::ids::EhrId;
use ferroehr::party_binding::BindingMapping;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::ehr_index::types::SubjectRef;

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

    /// Empties the table as a refill by an earlier release candidate does, and runs the
    /// migration.
    async fn loses_the_numbers(&self) {
        self.run("DELETE FROM party.binding_patient_identifier")
            .await;
        assert_eq!(self.found().await, Vec::new(), "the number finds nobody");
        self.migrates().await;
    }

    /// Runs the migration that looks for lost numbers.
    async fn migrates(&self) {
        let mut conn = ferroehr::db::acquire::acquire(&self.db.pool())
            .await
            .expect("a connection");
        let mut tx = sqlx::Connection::begin(&mut *conn)
            .await
            .expect("a transaction");
        for script in [
            "SET LOCAL search_path = party, ext, public",
            include_str!("../../migrations/party/0047_patient_identifiers_lost.sql"),
        ] {
            sqlx::raw_sql(script)
                .execute(&mut *tx)
                .await
                .expect("the migration runs");
        }
        tx.commit().await.expect("the commit");
    }

    /// Whether the step that writes the numbers back is open.
    async fn step_is_open(&self) -> bool {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM party.party_pending_step \
                             WHERE step = 'patient_identifiers')",
        )
        .fetch_one(&self.db.pool())
        .await
        .expect("the step reads")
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
    store.keeps_the_numbers().await;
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

#[tokio::test]
async fn a_store_that_lost_the_numbers_gets_them_back() {
    let store = Box::pin(Store::new()).await;
    store.loses_the_numbers().await;
    assert!(store.step_is_open().await, "the migration saw the loss");
    let restored = store
        .svc
        .restore_patient_identifiers()
        .await
        .expect("the step runs");
    assert_eq!(restored, 2, "both patients");
    store.keeps_the_numbers().await;
    assert!(!store.step_is_open().await, "the step is done");
}

#[tokio::test]
async fn without_a_patient_template_the_lost_numbers_wait() {
    let mut store = Box::pin(Store::new()).await;
    store.loses_the_numbers().await;
    store.svc = store.svc.with_binding_mapping(BindingMapping::default());
    let restored = store
        .svc
        .restore_patient_identifiers()
        .await
        .expect("the step is looked at");
    assert_eq!(restored, 0, "no template says where a number is");
    assert!(store.step_is_open().await, "a later start with one goes on");
}

#[tokio::test]
async fn a_store_that_holds_every_number_opens_no_step() {
    let store = Box::pin(Store::new()).await;
    store.migrates().await;
    assert!(!store.step_is_open().await);
}

#[tokio::test]
async fn the_statement_of_the_upgrade_page_shows_the_loss() {
    let statement = UPGRADES
        .split("<!-- patients-with-a-number -->")
        .nth(1)
        .and_then(|rest| rest.split("```").nth(1))
        .and_then(|block| block.strip_prefix("sql"))
        .expect("the page holds the statement")
        .trim()
        .trim_end_matches(';');
    let store = Box::pin(Store::new()).await;
    let pool = store.db.pool();
    let counted = || async {
        sqlx::query_as::<_, (i64, i64)>(statement)
            .fetch_one(&pool)
            .await
            .expect("the statement runs")
    };
    assert_eq!(counted().await, (2, 2));
    store.loses_the_numbers().await;
    assert_eq!(counted().await, (2, 0));
}
