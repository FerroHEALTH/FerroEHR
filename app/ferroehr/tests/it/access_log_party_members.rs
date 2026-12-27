// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One access record per request, with a member per party it served, against a
//! real `PostgreSQL` (shared testkit harness).
//!
//! A read of the demographic model that serves several parties writes one
//! entry and one member per party (EHDS Annex II 3.2, "every access event or
//! group of events"). A `PERSON` is its own subject, so a person without an
//! EHR finds the access as one with an EHR does (EHDS Art. 9(2)): by the
//! ITI-81 patient search and by AQL over `ACCESS_LOG_ENTRY`, in the subject
//! view and with nothing of who else the request served. A store of a 6.0.0
//! candidate, whose members all name an EHR, goes on under both. No openEHR
//! spec governs audit storage: our own design.

use std::sync::Arc;
use std::time::Duration;

use ferroehr::access_log::member::PartyClass;
use ferroehr::access_log::view::LogStanding;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;
use ferroehr::system_log::event::{
    AuditEvent, EventActionCode, EventOutcome, ObjectClass, QueryNaming, ServedParties,
};
use ferroehr::system_log::store::chains::AuditChain;
use ferroehr::system_log::store::{AuditCriterion, AuditElement, AuditToken, AuditTokenSystem};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection as _, Executor as _, PgPool};
use uuid::Uuid;

use crate::access_log_members::{Seeded, found, seed, tamper, written};

/// The namespace the store names its parties under.
const NAMESPACE: &str = "demographic";

/// The user who queries.
const NURSE: &str = "nurse-1";

/// The record of a demographic query that served `parties`, as the middleware
/// hands it over.
fn query(request: &str, parties: &[(Uuid, PartyClass)]) -> AuditEvent {
    let mut statement = AuditEvent::new(
        EventActionCode::Execute,
        ObjectClass::Query,
        EventOutcome::Success,
    );
    statement.domain = ferroehr::system_log::event::AccessDomain::Demographic;
    NURSE.clone_into(&mut statement.user_id);
    statement.request_id = Some(request.to_owned());
    statement.client_ip = Some("10.0.0.9".to_owned());
    statement.result_count = Some(u64::try_from(parties.len()).expect("a count"));
    statement.query = Some(QueryNaming::of("AQL", "SELECT p FROM PARTY p", None));
    statement.parties = Some(Arc::new(ServedParties {
        namespace: NAMESPACE.into(),
        parties: parties.to_vec(),
    }));
    statement
}

/// Records a query that served `parties` and waits until the log holds it.
async fn served(seeded: &Seeded, request: &str, parties: &[(Uuid, PartyClass)]) {
    let pool = seeded.db.pool();
    let before = written(&pool).await;
    seeded
        .sender
        .record(vec![query(request, parties)], None)
        .await
        .expect("the query is recorded");
    let expected = before + 1 + i64::try_from(parties.len()).expect("a count");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let records = written(&pool).await;
        if records == expected {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{records} of {expected} records"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The rows of the AQL query `aql` over the log of `seeded`, for `standing`.
async fn rows(seeded: &Seeded, aql: &str, standing: LogStanding) -> Vec<Value> {
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(
        &seeded.db.pool(),
    ))
    .with_audit_store(ferroehr::system_log::store::AuditStore::new(
        seeded.db.pool(),
    ));
    let request = AqlQueryRequest {
        log_standing: standing,
        ..AqlQueryRequest::default()
    };
    let outcome = Box::pin(svc.execute_aql(aql, None, &request))
        .await
        .unwrap_or_else(|error| panic!("{aql}: {error}"));
    outcome.result_set.to_value().expect("a RESULT_SET")["rows"]
        .as_array()
        .cloned()
        .expect("rows")
}

/// The standing of the person `person`, who has no EHR.
fn person_without_ehr(person: Uuid) -> LogStanding {
    LogStanding::person(Vec::new(), Some(person))
}

/// The chains of `pool` verify.
async fn verifies(pool: &PgPool, when: &str) {
    let findings = crate::fixtures::verify_chain(pool)
        .await
        .expect("the chains are verified");
    assert!(findings.is_empty(), "the log verifies {when}: {findings:?}");
}

/// A query that served two persons and a role writes one entry with three
/// members: each person finds their own by the ITI-81 patient search and by
/// AQL, in the subject view, and nothing shown to one names another.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_person_without_an_ehr_finds_the_query_that_served_them() {
    let seeded = seed().await;
    let pool = seeded.db.pool();
    let store = seeded.sender.store();
    let (jane, bram, role) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let entries = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM audit.access_log_entry")
            .fetch_one(&pool)
            .await
            .expect("the entries are counted")
    };
    let before = entries().await;
    let parties = [
        (jane, PartyClass::Person),
        (bram, PartyClass::Person),
        (role, PartyClass::Role),
    ];
    served(&seeded, "of-parties", &parties).await;
    assert_eq!(entries().await, before + 1, "one entry for the statement");
    let system: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit.audit_event WHERE request_id = 'of-parties'",
    )
    .fetch_one(&pool)
    .await
    .expect("the system records are counted");
    assert_eq!(system, 0, "and no record per party beside it");
    verifies(&pool, "with members that name a party").await;

    for (person, others) in [(jane, [bram, role]), (bram, [jane, role])] {
        let id = person.to_string();
        assert_eq!(
            found(store, vec![AuditCriterion::Patient(vec![id.clone()])]).await,
            1,
            "the ITI-81 search by patient"
        );
        let identified = AuditCriterion::Element(
            AuditElement::PatientIdentifier,
            vec![AuditToken {
                system: AuditTokenSystem::Any,
                code: Some(id.clone()),
            }],
        );
        assert_eq!(
            found(store, vec![identified]).await,
            1,
            "the ITI-81 search by patient identifier"
        );

        let own = rows(
            &seeded,
            "SELECT l, l/ehr_id/value, l/channel, l/accessor/credential/subject \
             FROM ACCESS_LOG_ENTRY l",
            person_without_ehr(person),
        )
        .await;
        let [row] = own.as_slice() else {
            panic!("one entry about the person: {own:?}");
        };
        assert_eq!(row[1], Value::Null, "the person has no EHR: {row}");
        assert_eq!(row[2], Value::Null, "the channel is withheld: {row}");
        assert_eq!(row[3], Value::Null, "the credential is withheld: {row}");
        assert_eq!(row[0]["items"][0]["rm_type"], json!("PERSON"), "{row}");
        assert_eq!(row[0]["items"][0]["object"]["id"]["value"], json!(id));
        assert_eq!(row[0]["items"].as_array().map(Vec::len), Some(1), "{row}");
        assert_eq!(row[0]["query"]["rows"], Value::Null, "nor how many: {row}");
        for other in others {
            assert!(
                !row.to_string().contains(&other.to_string()),
                "nobody else is named: {row}"
            );
        }

        // The condition is read in SQL and the row rendered in Rust, so both name the person.
        let by_item = format!(
            "SELECT l/items/object/id/value FROM ACCESS_LOG_ENTRY l \
             WHERE l/items/object/id/value = '{id}' AND l/items/rm_type = 'PERSON'"
        );
        assert_eq!(
            rows(&seeded, &by_item, LogStanding::Reviewer).await.len(),
            1,
            "a reviewer finds the access by the person"
        );
    }

    let position: i64 =
        sqlx::query_scalar("SELECT m.id FROM audit.access_log_member m WHERE m.party_id = $1")
            .bind(jane)
            .fetch_one(&pool)
            .await
            .expect("the member of the person");
    let (event, subject) = store
        .record(AuditChain::AccessLog, position)
        .await
        .expect("the member reads")
        .expect("the member is stored");
    assert_eq!(subject, Some(jane.to_string()));
    assert_eq!(event.object, ObjectClass::Demographic);
    assert_eq!(event.object_id, Some(jane.to_string()));
    assert_eq!(event.subject_namespace.as_deref(), Some(NAMESPACE));
    assert_eq!(event.result_count, None, "the count is of every party");
    let trail: Vec<(Option<String>, String, String)> = sqlx::query_as(
        "SELECT t.patient_id, t.resource_class, t.domain FROM audit.access_trail t \
          WHERE t.request_id = 'of-parties' AND t.resource_id = ANY ($1) \
          ORDER BY t.chain_seq",
    )
    .bind(vec![jane.to_string(), role.to_string()])
    .fetch_all(&pool)
    .await
    .expect("the trail is read");
    let shown = |patient: Option<Uuid>| {
        (
            patient.map(|id| id.to_string()),
            "demographic".to_owned(),
            "party".to_owned(),
        )
    };
    assert_eq!(
        trail,
        vec![shown(Some(jane)), shown(None)],
        "the trail names each party, and a patient only where it is a person"
    );
}

/// A person of whom neither an EHR nor a `PERSON` is known reads nothing: a
/// scope that names nothing never opens the whole log.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_person_nothing_is_known_of_is_refused() {
    let seeded = seed().await;
    let pool = seeded.db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool))
        .with_audit_store(ferroehr::system_log::store::AuditStore::new(pool.clone()));
    let request = AqlQueryRequest {
        log_standing: LogStanding::person(Vec::new(), None),
        ..AqlQueryRequest::default()
    };
    let refused = Box::pin(svc.execute_aql("SELECT l FROM ACCESS_LOG_ENTRY l", None, &request))
        .await
        .expect_err("nothing is theirs");
    assert!(
        matches!(refused, ferroehr::error::ServiceError::Forbidden(_)),
        "{refused}"
    );
}

/// The erasure ordered for one person replaces their member alone, and a
/// party moved or renamed inside a sealed window is reported.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_party_member_is_erased_alone_and_a_changed_one_is_reported() {
    for change in [
        "UPDATE audit.access_log_member SET party_id = '7d44b88c-4199-4bad-97dc-0000000000ff' \
          WHERE id = (SELECT max(id) FROM audit.access_log_member WHERE party_id IS NOT NULL)",
        "UPDATE audit.access_log_member SET party_class = 'GROUP' \
          WHERE id = (SELECT max(id) FROM audit.access_log_member WHERE party_id IS NOT NULL)",
    ] {
        let seeded = seed().await;
        let pool = seeded.db.pool();
        let (jane, bram) = (Uuid::now_v7(), Uuid::now_v7());
        let parties = [(jane, PartyClass::Person), (bram, PartyClass::Person)];
        served(&seeded, "of-two", &parties).await;
        let uid: Uuid = sqlx::query_scalar(
            "SELECT r.uid FROM audit.access_log_record r WHERE r.member_subject = $1",
        )
        .bind(jane.to_string())
        .fetch_one(&pool)
        .await
        .expect("the member's uid");
        seeded
            .checkpoints
            .store()
            .tombstone(
                &uid.to_string(),
                crate::access_log_members::removed(),
                crate::access_log_members::ground(),
            )
            .await
            .expect("the tombstone is written")
            .expect("the member is there");
        let left: Vec<Option<Uuid>> = sqlx::query_scalar(
            "SELECT m.party_id FROM audit.access_log_member m \
               JOIN audit.access_log_entry e ON e.id = m.entry_id \
              WHERE e.request_id = 'of-two' ORDER BY m.id",
        )
        .fetch_all(&pool)
        .await
        .expect("the members of the query");
        assert_eq!(left, vec![None, Some(bram)], "one member is erased");
        verifies(&pool, "over the tombstone").await;
        tamper(&pool, change).await;
        let findings = crate::fixtures::verify_chain(&pool)
            .await
            .expect("the chains are verified");
        assert!(!findings.is_empty(), "{change} is reported");
    }
}

/// A query that served thousands writes one entry and its members in one
/// statement, and the EHR index of the members takes none of them. A party
/// costs no more than twice the WAL among thousands that it does on a page, so
/// what a request writes grows with the number it served and no faster: twice,
/// since the splits of the index leaves fall on the thousands alone.
///
/// The WAL is that of this database's relations, since the server's other tests
/// write beside it. Full-page images follow the checkpoints, and the search
/// keys' pending list is merged when the chainer's rounds fall, so both are
/// printed and not held.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thousands_of_parties_are_the_members_of_one_entry() {
    let seeded = seed().await;
    let pool = seeded.db.pool();
    let size = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM audit.access_log_member m WHERE m.party_id IS NOT NULL",
        )
        .fetch_one(&pool)
        .await
        .expect("the members are counted")
    };
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_walinspect")
        .execute(&pool)
        .await
        .expect("pg_walinspect is installed");
    let mut a_party_costs = Vec::new();
    for (request, count) in [("a-page", 25_u32), ("a-count", 5_000)] {
        let parties: Vec<(Uuid, PartyClass)> = (0..count)
            .map(|_| (Uuid::now_v7(), PartyClass::Person))
            .collect();
        let before = size().await;
        let from: String = sqlx::query_scalar("SELECT pg_current_wal_insert_lsn()::text")
            .fetch_one(&pool)
            .await
            .expect("the LSN is read");
        served(&seeded, request, &parties).await;
        let to: String = sqlx::query_scalar("SELECT pg_current_wal_insert_lsn()::text")
            .fetch_one(&pool)
            .await
            .expect("the LSN is read");
        let mut bytes = 0;
        for (relation, data, pages) in
            crate::access_log_wal::wal_by_relation(&pool, &from, &to).await
        {
            println!("{count} persons, {relation}: {data} + {pages} B (data + full pages)");
            if !relation.contains("search_keys") {
                bytes += data;
            }
        }
        let each = bytes.div_euclid(i64::from(count));
        println!("{count} persons: {bytes} B of WAL, {each} B each");
        a_party_costs.push(each);
        assert_eq!(size().await - before, i64::from(count));
        let writers: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT m.xmin::text) FROM audit.access_log_member m \
               JOIN audit.access_log_entry e ON e.id = m.entry_id WHERE e.request_id = $1",
        )
        .bind(request)
        .fetch_one(&pool)
        .await
        .expect("the writers are counted");
        assert_eq!(writers, 1, "one transaction wrote every member");
    }
    let [on_a_page, among_thousands] = a_party_costs.as_slice() else {
        panic!("two requests were measured: {a_party_costs:?}");
    };
    assert!(*on_a_page > 0, "the members' WAL is read");
    assert!(
        among_thousands <= &(2 * on_a_page),
        "a party costs {among_thousands} B among 5,000 and {on_a_page} B on a page of 25"
    );
    verifies(&pool, "with thousands of members").await;
    reads_by_person_and_by_ehr(&pool).await;
}

/// Over the thousands of members of `pool`, the lookup of a person with an EHR
/// reads the members that name their `PERSON` by the subject index and the
/// members of the EHR by the EHR index, never the log in time order.
async fn reads_by_person_and_by_ehr(pool: &PgPool) {
    sqlx::raw_sql("ANALYZE audit.access_log_entry; ANALYZE audit.access_log_member")
        .execute(pool)
        .await
        .expect("the log is analyzed");
    let person: Uuid = sqlx::query_scalar(
        "SELECT m.party_id FROM audit.access_log_member m WHERE m.party_id IS NOT NULL LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .expect("a person");
    let scans = crate::access_log_aql::persons_scans(
        pool,
        "SELECT l FROM ACCESS_LOG_ENTRY l",
        &[ferroehr::ids::EhrId(Uuid::now_v7())],
        Some(person),
    )
    .await;
    for index in ["ix_access_log_member_subject", "ix_access_log_member_ehr"] {
        assert!(
            crate::access_log_aql::reads(&scans, index),
            "the lookup reads {index}: {scans:?}"
        );
    }
}

/// The text of `file` from `head` to the first `end` after it, `end`
/// included: a statement of an applied migration.
fn statement(file: &str, head: &str, end: &str) -> String {
    let from = file
        .find(head)
        .unwrap_or_else(|| panic!("the migration holds {head}"));
    let text = file.get(from..).expect("a boundary");
    let to = text
        .find(end)
        .unwrap_or_else(|| panic!("{head} ends with {end}"));
    text.get(..to + end.len()).expect("a boundary").to_owned()
}

/// Takes `pool`'s audit schema back to the one a candidate left at migration
/// `0020`: the relations and functions `0021` replaced as the earlier files
/// write them, and its columns gone.
#[expect(
    clippy::disallowed_methods,
    reason = "a test changes the schema on a raw pool connection, outside any request"
)]
async fn as_the_candidate_left_it(pool: &PgPool) {
    let members = include_str!("../../migrations/audit/0016_access_log_members.sql");
    let pages = include_str!("../../migrations/audit/0018_access_log_page_reads_once.sql");
    let mut statements = vec![
        "DROP VIEW audit.access_trail, audit.audit_record, audit.access_log_record, \
         audit.access_log_member_by_key"
            .to_owned(),
        "DROP FUNCTION audit.access_log_party_document(jsonb, text, text)".to_owned(),
        "ALTER TABLE audit.access_log_member DROP COLUMN party_id, DROP COLUMN party_class"
            .to_owned(),
        format!(
            "ALTER TABLE audit.access_log_member ADD {}",
            statement(
                members,
                "CONSTRAINT ck_access_log_member_removed",
                "category_content) = 0))"
            )
        ),
    ];
    for (file, head, end) in [
        (
            members,
            "CREATE FUNCTION audit.access_log_member_tombstone_only()",
            "$$;\n",
        ),
        (
            members,
            "CREATE FUNCTION audit.access_log_member_search()",
            "$$;\n",
        ),
        (
            members,
            "CREATE OR REPLACE VIEW audit.access_log_record AS",
            ";\n",
        ),
        (
            pages,
            "CREATE OR REPLACE VIEW audit.access_log_member_by_key AS",
            ";\n",
        ),
        (
            members,
            "CREATE OR REPLACE VIEW audit.audit_record AS",
            ";\n",
        ),
        (
            members,
            "CREATE OR REPLACE VIEW audit.access_trail AS",
            ";\n",
        ),
    ] {
        statements.push(statement(file, head, end).replacen(
            "CREATE FUNCTION",
            "CREATE OR REPLACE FUNCTION",
            1,
        ));
    }
    statements.push("DELETE FROM audit._sqlx_migrations WHERE version > 20".to_owned());
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    for statement in statements {
        tx.execute(AssertSqlSafe(statement.clone()))
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    tx.commit().await.expect("commit");
}

/// Every stored member with its digest.
async fn digests(pool: &PgPool) -> Vec<(i64, Option<Uuid>, Vec<u8>)> {
    sqlx::query_as(
        "SELECT m.id, m.ehr_id, m.content_digest FROM audit.access_log_member m ORDER BY m.id",
    )
    .fetch_all(pool)
    .await
    .expect("the members are read")
}

/// The log of a candidate, whose members all name an EHR, takes the
/// migration: every member keeps its EHR and its digest, the chain verifies
/// over them, the person's search finds them, and a query over persons goes
/// into the same log.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_members_of_a_candidates_store_stay_and_verify() {
    let seeded = seed().await;
    let pool = seeded.db.pool();
    as_the_candidate_left_it(&pool).await;
    let before = digests(&pool).await;
    assert!(
        !before.is_empty() && before.iter().all(|(_, ehr, _)| ehr.is_some()),
        "the candidate's members name EHRs"
    );

    ferroehr::db::run_migrations(&pool)
        .await
        .expect("the later migration applies");

    assert_eq!(digests(&pool).await, before, "no member is written again");
    verifies(&pool, "after the upgrade").await;
    let store = seeded.sender.store();
    assert_eq!(
        found(
            store,
            vec![AuditCriterion::Patient(vec![
                crate::access_log_members::patient(3)
            ])]
        )
        .await,
        crate::access_log_members::reaching(3),
        "a patient of the candidate finds what they found"
    );

    let (jane, bram) = (Uuid::now_v7(), Uuid::now_v7());
    let parties = [(jane, PartyClass::Person), (bram, PartyClass::Person)];
    served(&seeded, "after-the-upgrade", &parties).await;
    assert_eq!(
        found(store, vec![AuditCriterion::Patient(vec![jane.to_string()])]).await,
        1,
        "and a person served after it finds the query"
    );
    verifies(&pool, "over both kinds of member").await;
}
