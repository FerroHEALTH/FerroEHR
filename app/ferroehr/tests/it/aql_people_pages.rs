// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a page of people costs an application that asks for it in AQL
//! (#8418): the newest records with the subject each names, the persons of
//! such a page by their ids or by an identifier, the records of given ids or
//! subjects, a page of parties, and a person by date of birth. Each reads the rows of its page and not the store. No openEHR spec
//! governs access paths: our own design.

use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::aql::sql::PreparedQuery;
use ferroehr::db::domain::DomainPools;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::service::query::request::AqlQueryRequest;
use serde_json::Value;
use sqlx::{Executor as _, PgPool};

use crate::fixtures::{create_ehr_for_party, create_ehr_subject, set_not_queryable};
use crate::latest_head_fan_out::grow;
use crate::patient_fixtures::{FEMALE, patient, service};
use crate::policy_fixtures::create;
use crate::storage_plans::{EXPLAIN, aql_sql_with, explain_tx, render, scans};

/// The people of the store, each a `PERSON` with an EHR of its own.
const PEOPLE: u32 = 200;

/// The other people beside them, where a case needs a store its page is a small
/// part of.
const OTHERS: u32 = 10_000;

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

/// The namespace that issued each person an identifier.
const ISSUER: &str = "urn:example:register";

/// The identifier of the `index`th person.
fn carried(index: u32) -> String {
    format!("SYN-{index:06}")
}

/// `person` carrying `id` as an identifier of [`ISSUER`].
fn carrying(mut person: Value, id: &str) -> Value {
    person["details"]["items"]
        .as_array_mut()
        .expect("the details hold items")
        .push(serde_json::json!({
            "_type": "ELEMENT", "archetype_node_id": "id3",
            "name": { "_type": "DV_TEXT", "value": "Identifier" },
            "value": { "_type": "DV_IDENTIFIER", "id": id,
                       "issuer": ISSUER, "type": "registration" }
        }));
    person
}

/// `values` as the parameters `{key}0`, `{key}1` and so on, and the list of
/// a `matches` that names them.
fn list(key: char, values: impl IntoIterator<Item = String>) -> (Params, String) {
    let mut parameters = Params::default();
    let mut named = Vec::new();
    for (index, value) in values.into_iter().enumerate() {
        let name = format!("{key}{index}");
        parameters = parameters.with(&name, ParamValue::Str(value));
        named.push(format!("${name}"));
    }
    (parameters, format!("{{{}}}", named.join(", ")))
}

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
        let body = carrying(
            patient(&format!("Ada Proef {index}"), &born(index), FEMALE),
            &carried(index),
        );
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

/// Copies the versioned object `of` [`OTHERS`] times, each copy with the values
/// `with` in place of those columns and the values `held` in place of those of
/// its nodes, and takes the statistics.
///
/// A list of 25 names an eighth of [`PEOPLE`], where reading every row is
/// the cheaper plan and the right one. A page is a small part of a store that
/// serves patients, so a case that finds given people asks such a store.
async fn others(pool: &PgPool, of: &str, with: &[(&str, &str)], held: &[(&str, &str)]) {
    let of = format!("b.vo_id = '{of}'");
    let nodes = [with, held].concat();
    for (table, values) in [
        ("version", with),
        ("vo_head", with),
        ("node", nodes.as_slice()),
    ] {
        grow(pool, (table, OTHERS), &of, values).await;
    }
    pool.execute("ANALYZE")
        .await
        .expect("take the statistics of the grown store");
}

/// Adds the EHRs of [`OTHERS`], each with a subject and an `EHR_STATUS` of its
/// own, to the clinical store.
async fn other_records(pool: &PgPool) {
    let ehr = "('00000000-0000-7000-a000-' || lpad(to_hex(i), 12, '0'))::uuid";
    let status = "('00000000-0000-7000-b000-' || lpad(to_hex(i), 12, '0'))::uuid";
    let (of, object): (uuid::Uuid, uuid::Uuid) =
        sqlx::query_as("SELECT ehr_id, vo_id FROM vo_head WHERE kind = 'EHR_STATUS' LIMIT 1")
            .fetch_one(pool)
            .await
            .expect("an EHR to copy");
    let own = [
        ("id", ehr),
        (
            "subject_id",
            "'00000000-0000-7000-8000-' || lpad(to_hex(i), 12, '0')",
        ),
        ("subject_digest", "NULL::bytea"),
        ("time_created", "b.time_created - i * interval '1 minute'"),
    ];
    grow(pool, ("ehr", OTHERS), &format!("b.id = '{of}'"), &own).await;
    let with = [("vo_id", status), ("ehr_id", ehr)];
    others(pool, &object.to_string(), &with, &[]).await;
}

/// Adds the persons of [`OTHERS`], each with a name and an identifier of its
/// own, to the party store; `person` is the last of [`PEOPLE`].
async fn other_persons(pool: &PgPool, person: &str) {
    let last = PEOPLE - 1;
    let own = |column: &str| {
        format!(
            "replace(replace(b.{column}::text, '{}', 'OTH-' || i), 'Ada Proef {last}', 'Bo ' || i)",
            carried(last)
        )
    };
    let (text, data) = (own("value_text"), format!("{}::jsonb", own("data")));
    let id = "('00000000-0000-7000-a000-' || lpad(to_hex(i), 12, '0'))::uuid";
    let held = [("value_text", text.as_str()), ("data", data.as_str())];
    others(pool, person, &[("vo_id", id)], &held).await;
}

/// Asserts that `prepared`, whose order an index can hand over, sorts nothing
/// and that each scan reads fewer rows than the store holds people.
async fn assert_reads_its_page(name: &str, pool: &PgPool, prepared: PreparedQuery) {
    assert_reads_few(name, pool, prepared, "SET LOCAL enable_sort = off").await;
}

/// Asserts that `prepared`, whose few rows are found first and then sorted,
/// reads in each scan fewer rows than the store holds people.
async fn assert_enters_by_an_index(name: &str, pool: &PgPool, prepared: PreparedQuery) {
    assert_reads_few(name, pool, prepared, "SET LOCAL enable_seqscan = off").await;
}

/// The plan of `prepared`, run under `setting`.
async fn explained(pool: &PgPool, prepared: PreparedQuery, setting: &'static str) -> Value {
    let mut tx = explain_tx(pool).await;
    tx.execute(setting).await.expect("set the planner");
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("{EXPLAIN}{}", prepared.sql)),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the page");
    tx.rollback().await.expect("roll the explain back");
    plan
}

/// Asserts that no scan of `prepared` walks the store for the rows it names:
/// each reads fewer rows than [`PEOPLE`], those its filter drops included.
async fn assert_drops_few(name: &str, pool: &PgPool, prepared: PreparedQuery) {
    let plan = explained(pool, prepared, "SET LOCAL enable_seqscan = off").await;
    let plan = crate::served_q::query_plan(&plan);
    let scans = scans(&plan);
    assert!(!scans.is_empty(), "{name}: the plan reads something");
    let read = scans
        .iter()
        .map(|scan| (scan.rows + scan.dropped) * scan.loops)
        .fold(0.0, f64::max);
    assert!(
        read < f64::from(PEOPLE),
        "{name}: one scan reads {read} rows for {PAGE} named ones:\n{}",
        render(&scans)
    );
}

/// Asserts that each scan of `prepared`, planned under `setting`, reads fewer
/// rows than the store holds people.
async fn assert_reads_few(
    name: &str,
    pool: &PgPool,
    prepared: PreparedQuery,
    setting: &'static str,
) {
    let plan = explained(pool, prepared, setting).await;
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

/// The persons a page of records names in another namespace, found by the
/// identifiers they carry.
#[tokio::test]
async fn the_persons_of_a_page_are_read_by_their_identifiers() {
    let (_db, _svc, pools, persons) = Box::pin(seeded()).await;
    let last = persons.last().expect("a person to copy");
    other_persons(&pools.party, last).await;
    let (parameters, listed) = list('i', (0..PAGE.into()).map(carried));
    let aql = format!("SELECT p FROM PERSON p WHERE p/details/items/value/id matches {listed}");
    let lookup = aql_sql_with(&aql, &parameters, Vec::new(), None);
    assert_reads_its_page("the carriers of a page", &pools.party, lookup).await;
}

/// The records of the subjects a search found, and of the EHR ids another
/// list names.
#[tokio::test]
async fn the_records_of_given_subjects_or_ids_are_read_by_them() {
    let (_db, _svc, pools, persons) = Box::pin(seeded()).await;
    other_records(&pools.clinical).await;
    let compared: Vec<String> = (0..PAGE)
        .map(|index| format!("e/ehr_status/subject/external_ref/id/value = $s{index}"))
        .collect();
    let page = persons.iter().take(PAGE.into()).cloned();
    let (parameters, _) = list('s', page);
    let aql = RECORDS.replace(
        " ORDER BY",
        &format!(" WHERE ({}) ORDER BY", compared.join(" OR ")),
    );
    let found = aql_sql_with(&aql, &parameters, Vec::new(), Some(PAGE.into()));
    assert_enters_by_an_index("the records of a search", &pools.clinical, found).await;

    let ehrs: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM ehr LIMIT 25")
        .fetch_all(&pools.clinical)
        .await
        .expect("the EHR ids");
    let (parameters, listed) = list('e', ehrs.iter().map(uuid::Uuid::to_string));
    let aql = RECORDS.replace(
        " ORDER BY e/time_created/value DESC",
        &format!(" WHERE e/ehr_id/value matches {listed}"),
    );
    let named = aql_sql_with(&aql, &parameters, Vec::new(), None);
    assert_reads_its_page("the records of a list", &pools.clinical, named).await;
}

/// A list of EHR ids, of subjects or of party ids reaches each row it names
/// by a key: no scan walks the store and drops the others.
#[tokio::test]
async fn a_list_of_ids_drops_no_other_row_of_the_store() {
    let (_db, _svc, pools, persons) = Box::pin(seeded()).await;
    other_records(&pools.clinical).await;
    other_persons(&pools.party, persons.last().expect("a person to copy")).await;
    let page = || persons.iter().take(PAGE.into());

    let ehrs: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM ehr LIMIT 25")
        .fetch_all(&pools.clinical)
        .await
        .expect("the EHR ids");
    for (path, key, values) in [
        (
            "e/ehr_id/value",
            'e',
            ehrs.iter().map(uuid::Uuid::to_string).collect::<Vec<_>>(),
        ),
        (
            "e/ehr_status/subject/external_ref/id/value",
            's',
            page().cloned().collect(),
        ),
    ] {
        let (parameters, listed) = list(key, values);
        let aql = RECORDS.replace(
            " ORDER BY",
            &format!(" WHERE {path} matches {listed} ORDER BY"),
        );
        let read = aql_sql_with(&aql, &parameters, Vec::new(), None);
        assert_drops_few(path, &pools.clinical, read).await;
    }

    let (parameters, _) = list('p', page().map(|person| format!("{person}::*")));
    let compared: Vec<String> = (0..PAGE)
        .map(|index| format!("p/uid/value LIKE $p{index}"))
        .collect();
    let aql = format!("SELECT p FROM PERSON p WHERE {}", compared.join(" OR "));
    let read = aql_sql_with(&aql, &parameters, Vec::new(), None);
    assert_drops_few("the persons of a list", &pools.party, read).await;
}

/// A list answers each record it names once: an id named twice, one no record
/// has, a text that is no id and a record under a restriction of processing
/// (GDPR Art. 18) add no row, and `NOT` answers the records it does not name.
#[tokio::test]
async fn a_mixed_list_answers_the_records_it_names_once() {
    let (_db, svc) = service().await;
    let mut ehrs = Vec::new();
    let mut persons = Vec::new();
    for name in ["Ada Proef", "Bram Proef", "Cato Proef"] {
        let (person, uid) = create(
            &svc,
            PartyKind::Person,
            &patient(name, "1980-01-01", FEMALE),
        )
        .await
        .expect("the person is created");
        ehrs.push(create_ehr_for_party(&svc, person).await);
        persons.push((person.0, uid));
    }
    let [named, other, restricted] = ehrs[..] else {
        panic!("three records");
    };
    svc.restrict_processing(restricted, None, "gdpr-18-1-d", None)
        .await
        .expect("the restriction is recorded");
    let unknown = uuid::Uuid::now_v7();
    let listed = format!(
        "e/ehr_id/value matches {{'{0}', '{unknown}', '{1}', 'no id', '{0}'}}",
        named.0, restricted.0
    );
    for (condition, found) in [(listed.clone(), named), (format!("NOT {listed}"), other)] {
        let aql = format!("SELECT e/ehr_id/value FROM EHR e WHERE {condition}");
        assert_eq!(
            answered(&svc, &aql).await,
            serde_json::json!([[found.0]]),
            "{condition}"
        );
    }

    let (person, uid) = &persons[0];
    let aql = format!(
        "SELECT p/uid/value FROM PERSON p WHERE p/uid/value LIKE '{person}::*' \
         OR p/uid/value LIKE '{unknown}::*' OR p/uid/value LIKE '{person}::*'"
    );
    assert_eq!(answered(&svc, &aql).await, serde_json::json!([[uid]]));
}

/// A search by date of birth that names no archetype reads the persons born on
/// that day, so a `PERSON` of a site's own archetype is found too.
#[tokio::test]
async fn a_search_by_date_of_birth_in_any_archetype_reads_those_persons() {
    let (_db, _svc, pools, _persons) = Box::pin(seeded()).await;
    let parameters = Params::default().with("born", ParamValue::Str(born(PEOPLE.div_euclid(2))));
    for path in [
        "p/details/items/value/value",
        "p/details/items/items/value/value",
    ] {
        let search = aql_sql_with(
            &format!("SELECT p FROM PERSON p WHERE {path} = $born ORDER BY p/uid/value DESC"),
            &parameters,
            Vec::new(),
            Some(51),
        );
        assert_enters_by_an_index(path, &pools.party, search).await;
    }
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
    let ada = carrying(patient("Ada Proef", "1980-01-01", FEMALE), "SYN-4410");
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

/// The rows `aql` answers the service.
async fn answered(svc: &FerroEhrService, aql: &str) -> Value {
    svc.execute_aql(aql, None, &AqlQueryRequest::default())
        .await
        .expect("the query is answered")
        .result_set
        .to_value()
        .expect("a result set")["rows"]
        .take()
}

/// A search asks for the persons first and then for their records: by name or
/// date of birth in any archetype, by the id or the identifier a record names
/// its subject by, and narrowed to the records that take no change. A record
/// that is not queryable is in neither the page nor its count.
#[tokio::test]
async fn a_patient_search_finds_the_persons_and_then_their_records() {
    let (_db, svc) = service().await;
    let ada = carrying(patient("Ada Proef", "1980-01-01", FEMALE), "SYN-4410");
    let (person, uid) = create(&svc, PartyKind::Person, &ada)
        .await
        .expect("the person is created");
    create(
        &svc,
        PartyKind::Person,
        &patient("Bram Voorbeeld", "1981-01-01", FEMALE),
    )
    .await
    .expect("another person is created");
    let by_id = create_ehr_for_party(&svc, person).await;
    let subject = SubjectRef::person("SYN-4410".to_owned(), ISSUER.to_owned());
    let by_identifier = create_ehr_subject(&svc, &subject).await;

    let persons = serde_json::json!([[uid]]);
    for condition in [
        "p/details/items/value/value = '1980-01-01'",
        "p/identities/details/items/value/value LIKE '*Proef*'",
        "p/details/items/value/value = '1980-01-01' \
         AND (p/identities/details/items/value/value LIKE '*Ada*')",
        "p/details/items/value/id matches {'SYN-4410', 'SYN-4411'}",
    ] {
        let aql = format!(
            "SELECT p/uid/value FROM PERSON p WHERE {condition} \
             ORDER BY p/uid/value DESC LIMIT 51"
        );
        assert_eq!(answered(&svc, &aql).await, persons, "{condition}");
    }

    let of_ada = format!(
        "FROM EHR e WHERE (e/ehr_status/subject/external_ref/id/value = '{person}' \
         OR (e/ehr_status/subject/external_ref/id/value = 'SYN-4410' \
         AND e/ehr_status/subject/external_ref/namespace = '{ISSUER}'))",
        person = person.0
    );
    let page =
        format!("SELECT e/ehr_id/value {of_ada} ORDER BY e/time_created/value DESC LIMIT 25");
    let count = format!("SELECT COUNT(e/ehr_id/value) {of_ada}");
    assert_eq!(
        answered(&svc, &page).await,
        serde_json::json!([[by_identifier.0], [by_id.0]])
    );
    assert_eq!(answered(&svc, &count).await, serde_json::json!([[2]]));
    let closed = format!("{count} AND e/ehr_status/is_modifiable = false");
    assert_eq!(answered(&svc, &closed).await, serde_json::json!([[0]]));

    set_not_queryable(&svc, by_id).await;
    assert_eq!(
        answered(&svc, &page).await,
        serde_json::json!([[by_identifier.0]])
    );
    assert_eq!(answered(&svc, &count).await, serde_json::json!([[1]]));
}

/// An EHR id in capitals names the same EHR in every form of condition (BASE
/// `base_types` master05 §Composite Identifiers and Case, #8444).
#[tokio::test]
async fn an_ehr_id_in_capitals_finds_the_ehr_in_every_form() {
    let (_db, svc) = service().await;
    let ehr = crate::fixtures::create_ehr(&svc).await.0;
    crate::fixtures::create_ehr(&svc).await;
    let id = ehr.to_string().to_uppercase();
    for named in [
        format!("FROM EHR e WHERE e/ehr_id/value = '{id}'"),
        format!("FROM EHR e WHERE e/ehr_id/value matches {{'{id}'}}"),
        format!("FROM EHR e WHERE e/ehr_id/value = '{id}' OR e/ehr_id/value = '{ehr}'"),
        format!("FROM EHR e[ehr_id/value = '{id}']"),
    ] {
        assert_eq!(
            answered(&svc, &format!("SELECT e/ehr_id/value {named}")).await,
            serde_json::json!([[ehr]]),
            "{named}"
        );
    }
}

/// The rows the scans of `prepared` read, those their filters drop included.
async fn rows_read(pool: &PgPool, prepared: PreparedQuery) -> f64 {
    let plan = explained(pool, prepared, "SET LOCAL enable_seqscan = off").await;
    scans(&crate::served_q::query_plan(&plan))
        .iter()
        .map(|scan| (scan.rows + scan.dropped) * scan.loops)
        .sum()
}

/// A predicate on the creation time of an `EHR` reads the EHRs it keeps, by the
/// index over that time, and what they contain costs what the condition in
/// `WHERE` costs, one on the stored system id included (#8499, #8536).
#[tokio::test]
async fn an_ehr_predicate_reads_the_ehrs_it_keeps() {
    let (_db, _svc, pools, _persons) = Box::pin(seeded()).await;
    let pool = &pools.clinical;
    other_records(pool).await;
    let bound: String = sqlx::query_scalar(
        "SELECT to_jsonb(time_created) #>> '{}' FROM ehr ORDER BY time_created LIMIT 1 OFFSET 25",
    )
    .fetch_one(pool)
    .await
    .expect("the time of the 26th EHR");
    let parameters = Params::default().with("t", ParamValue::Str(bound));
    let of = |aql: &str| aql_sql_with(aql, &parameters, Vec::new(), None);

    let early = of("SELECT e/ehr_id/value FROM EHR e[time_created/value < $t]");
    assert_drops_few("the EHRs before a time", pool, early).await;

    for contained in ["", " CONTAINS EHR_STATUS s"] {
        let select = "SELECT e/ehr_id/value FROM EHR e";
        let inside = format!("{select}[time_created/value < $t]{contained}");
        let beside = format!("{select}{contained} WHERE e/time_created/value < $t");
        let (inside_reads, beside_reads) = (
            rows_read(pool, of(&inside)).await,
            rows_read(pool, of(&beside)).await,
        );
        assert!(
            inside_reads <= beside_reads,
            "{inside} reads {inside_reads} rows, and in WHERE {beside_reads}"
        );
    }

    let select = "SELECT e/ehr_id/value FROM EHR e";
    let inside = format!("{select}[system_id/value = 'elsewhere']");
    let beside = format!("{select} WHERE e/system_id/value = 'elsewhere'");
    let mut reads = Vec::new();
    for aql in [&inside, &beside] {
        let prepared = aql_sql_with(aql, &Params::default(), Vec::new(), None);
        reads.push(rows_read(pool, prepared).await);
    }
    assert!(
        reads[0] <= reads[1],
        "{inside} reads {} rows, and in WHERE {}",
        reads[0],
        reads[1]
    );
}

/// A `VERSION` under `NOT CONTAINS` and under `OR` of one EHR reads the versions
/// of that EHR and no other (#8499).
#[tokio::test]
async fn a_version_an_ehr_does_not_contain_reads_that_ehr() {
    let (_db, _svc, pools, _persons) = Box::pin(seeded()).await;
    let pool = &pools.clinical;
    other_records(pool).await;
    let ehr: String = sqlx::query_scalar("SELECT id::text FROM ehr ORDER BY id LIMIT 1")
        .fetch_one(pool)
        .await
        .expect("an EHR");
    let deleted = "VERSION v[commit_audit/change_type/value = 'deleted']";
    for contained in [
        "NOT CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c".to_owned(),
        format!("NOT CONTAINS {deleted}"),
        format!("CONTAINS ({deleted} OR (VERSION w CONTAINS EHR_STATUS s))"),
    ] {
        let aql = format!("SELECT e/ehr_id/value FROM EHR e[ehr_id/value = '{ehr}'] {contained}");
        let prepared = aql_sql_with(&aql, &Params::default(), Vec::new(), None);
        assert_drops_few(&aql, pool, prepared).await;
    }
}
