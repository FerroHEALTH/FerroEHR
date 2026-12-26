// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a page of people costs an application that asks for it in AQL
//! (#8418): the newest records with the subject each names, the persons of
//! such a page by their ids, a page of parties, and a person by date of
//! birth. Each reads the rows of its page and not the store. No openEHR spec
//! governs access paths: our own design.

use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::aql::sql::PreparedQuery;
use ferroehr::db::domain::DomainPools;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::Value;
use sqlx::{Executor as _, PgPool};

use crate::fixtures::create_ehr_for_party;
use crate::patient_list::{FEMALE, patient, service};
use crate::policy_fixtures::create;
use crate::storage_plans::{EXPLAIN, aql_sql_with, explain_tx, render, scans};

/// The people of the store, each a `PERSON` with an EHR of its own.
const PEOPLE: u32 = 200;

/// The rows of one page.
const PAGE: u8 = 25;

/// The newest records, each with its status and the subject it names.
const RECORDS: &str = "SELECT e/ehr_id/value, e/time_created/value, \
     e/ehr_status/is_queryable, e/ehr_status/is_modifiable, \
     e/ehr_status/subject/external_ref/id/value, \
     e/ehr_status/subject/external_ref/namespace \
     FROM EHR e ORDER BY e/time_created/value DESC";

/// The newest parties: a party's id is a UUID of version 7, so its order is
/// the order the parties were created in.
const PARTIES: &str = "SELECT p FROM PARTY p ORDER BY p/uid/value DESC";

/// The date of birth of the `index`th person.
fn born(index: u32) -> String {
    format!("{}-01-01", 1800 + index)
}

/// A store of [`PEOPLE`] with the statistics a running one has, and the ids
/// of the persons.
async fn seeded() -> (testkit::TestDb, FerroEhrService, DomainPools, Vec<String>) {
    let (db, svc) = service().await;
    let mut persons = Vec::new();
    for index in 0..PEOPLE {
        let body = patient(&format!("Ada Proef {index}"), &born(index), FEMALE);
        let (person, _) = create(&svc, PartyKind::Person, &body)
            .await
            .expect("the person is created");
        create_ehr_for_party(&svc, person).await;
        persons.push(person.0.to_string());
    }
    let pools = DomainPools::from_shared(&db.pool());
    for pool in [&pools.clinical, &pools.party] {
        pool.execute("ANALYZE")
            .await
            .expect("give the planner statistics over the seeded people");
    }
    (db, svc, pools, persons)
}

/// Asserts that `prepared`, whose order an index can hand over, sorts nothing
/// and that each scan reads fewer rows than the store holds people.
async fn assert_reads_its_page(name: &str, pool: &PgPool, prepared: PreparedQuery) {
    let mut tx = explain_tx(pool).await;
    tx.execute("SET LOCAL enable_sort = off")
        .await
        .expect("discourage a sort");
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("{EXPLAIN}{}", prepared.sql)),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the page");
    tx.rollback().await.expect("roll the explain back");
    let blocks = plan
        .pointer("/0/Plan/Shared Hit Blocks")
        .and_then(Value::as_f64)
        .expect("the root plan node reports its buffers");
    let scans = scans(&crate::served_q::query_plan(&plan));
    let read = render(&scans);
    assert!(!scans.is_empty(), "{name}: the plan reads something");
    assert!(
        scans
            .iter()
            .all(|scan| scan.rows * scan.loops < f64::from(PEOPLE)),
        "{name}: a page reads its own rows, not one per person of the store \
         ({blocks} blocks over {PEOPLE} people):\n{read}"
    );
}

/// A page of the newest records reads the records of the page.
#[tokio::test]
async fn a_page_of_the_newest_records_reads_that_page() {
    let (_db, _svc, pools, _persons) = Box::pin(seeded()).await;
    let page = aql_sql_with(RECORDS, &Params::default(), Vec::new(), Some(PAGE.into()));
    assert_reads_its_page("the newest records", &pools.clinical, page).await;
}

/// A page of the newest parties reads the parties of the page.
#[tokio::test]
async fn a_page_of_the_newest_parties_reads_that_page() {
    let (_db, _svc, pools, _persons) = Box::pin(seeded()).await;
    let page = aql_sql_with(PARTIES, &Params::default(), Vec::new(), Some(PAGE.into()));
    assert_reads_its_page("the newest parties", &pools.party, page).await;
}

/// The persons a page of records names, found by the ids their references
/// hold, which carry no version.
#[tokio::test]
async fn the_persons_of_a_page_are_read_by_their_ids() {
    let (_db, _svc, pools, persons) = Box::pin(seeded()).await;
    let mut parameters = Params::default();
    let mut compared = Vec::new();
    for (index, person) in persons.iter().take(PAGE.into()).enumerate() {
        let name = format!("p{index}");
        compared.push(format!("p/uid/value LIKE ${name}"));
        parameters = parameters.with(&name, ParamValue::Str(format!("{person}::*")));
    }
    let aql = format!("SELECT p FROM PERSON p WHERE {}", compared.join(" OR "));
    let lookup = aql_sql_with(&aql, &parameters, Vec::new(), None);
    assert_reads_its_page("the persons of a page", &pools.party, lookup).await;
}

/// A search by date of birth reads the persons born on that day.
#[tokio::test]
async fn a_search_by_date_of_birth_reads_those_persons() {
    let (_db, _svc, pools, _persons) = Box::pin(seeded()).await;
    let parameters = Params::default().with("born", ParamValue::Str(born(PEOPLE.div_euclid(2))));
    let search = aql_sql_with(
        "SELECT p FROM PERSON p WHERE p/details[id2]/items[id4]/value/value = $born",
        &parameters,
        Vec::new(),
        Some(PAGE.into()),
    );
    assert_reads_its_page("a date of birth", &pools.party, search).await;
}

/// The search an application sends finds a person by a part of the name and
/// by a whole identifier, never by a part of one.
#[tokio::test]
async fn a_party_search_matches_a_name_part_or_a_whole_identifier() {
    let (_db, svc) = service().await;
    let mut ada = patient("Ada Proef", "1980-01-01", FEMALE);
    ada["details"]["items"]
        .as_array_mut()
        .expect("the details hold items")
        .push(serde_json::json!({
            "_type": "ELEMENT", "archetype_node_id": "id3",
            "name": { "_type": "DV_TEXT", "value": "Identifier" },
            "value": { "_type": "DV_IDENTIFIER", "id": "SYN-4410",
                       "issuer": "urn:example:register", "type": "registration" }
        }));
    let bram = patient("Bram Voorbeeld", "1981-01-01", FEMALE);
    let mut created = Vec::new();
    for body in [&ada, &bram] {
        let (_, uid) = create(&svc, PartyKind::Person, body)
            .await
            .expect("the person is created");
        created.push(uid);
    }
    for (term, found) in [
        ("Voorb", created.get(1)),
        ("SYN-4410", created.first()),
        ("SYN-44", None),
    ] {
        let aql = format!(
            "SELECT p/uid/value FROM PARTY p \
             WHERE p/identities/details/items/value/value LIKE '*{term}*' \
                OR p/details/items/value/id = '{term}' \
                OR p/details/items/items/value/id = '{term}' \
             ORDER BY p/uid/value DESC LIMIT 25"
        );
        let answered = svc
            .execute_aql(&aql, None, &AqlQueryRequest::default())
            .await
            .expect("the search is answered")
            .result_set
            .to_value()
            .expect("a result set");
        let expected: Vec<Value> = found.iter().map(|uid| serde_json::json!([uid])).collect();
        assert_eq!(answered["rows"], Value::Array(expected), "searched {term}");
    }
}
