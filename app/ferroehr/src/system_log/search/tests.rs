// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

use super::*;

/// The `search_tokens` value of each of `records` on `conn`, as the text of
/// an `integer[]`, storing every token and set the store does not hold yet.
async fn record_tokens(
    conn: &mut PgConnection,
    records: Vec<BTreeSet<SearchToken>>,
) -> Result<Vec<String>, AuditError> {
    stored_tokens(
        conn,
        crate::system_log::store::batch::TokenArgs::of(records)?,
    )
    .await
}

/// The tokens read from the typed resource, and those read from the search
/// facts of the exchange it is written from, are those its JSON document
/// holds at the nodes the profile's matching reads, for every kind of
/// record: unclassified exchanges and classified EHDS access records,
/// with and without a patient (#6005, #7552).
#[test]
fn the_typed_resource_holds_the_documents_tokens() {
    use crate::system_log::categories::{AccessedContent, Classifier, QueryConstraints};
    use crate::system_log::message::AuditContext;
    use proptest::prelude::*;
    let ctx = AuditContext {
        source_id: "ferroehr".to_owned(),
        enterprise_site_id: "1f332a66-0000-0000-0000-000000000001".to_owned(),
        server_ip: "10.42.23.77".to_owned(),
        value_if_missing: "UNKNOWN".to_owned(),
        ..AuditContext::default()
    };
    let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig::with_cases(2048));
    let strategy = (
        crate::access_log::stored_form::parts::tests::event(),
        any::<bool>(),
        proptest::option::of("[ -~]{1,12}"),
        proptest::option::of("[0-9.]{7,15}"),
    );
    runner
        .run(&strategy, |(mut event, classified, subject, address)| {
            event.client_ip = address;
            if classified {
                event.domain = crate::system_log::event::AccessDomain::Ehr;
                event.category = Some(Classifier::default().classify(
                    &AccessedContent::Query(QueryConstraints {
                        reaches_content: true,
                        ..QueryConstraints::default()
                    }),
                    false,
                ));
            }
            let subject = subject.as_deref();
            let resource = crate::system_log::fhir::to_resource(&event, &ctx, subject);
            let document = crate::system_log::fhir::to_fhir(&event, &ctx, subject);
            match (resource, document) {
                (Ok(resource), Ok(document)) => {
                    let tokens = document_tokens(&document, &event);
                    prop_assert_eq!(
                        resource_tokens(resource.as_resource(), &event),
                        tokens.clone()
                    );
                    let facts = crate::system_log::fhir::search_facts(
                        &event,
                        &ctx,
                        subject,
                        crate::system_log::fhir::Facts::Whole,
                    )
                    .expect("the facts of a record that renders");
                    prop_assert_eq!(fact_tokens(facts, &event), tokens);
                }
                (Err(_), Err(_)) => {}
                _ => prop_assert!(false, "both render or neither does"),
            }
            Ok(())
        })
        .expect("every record's tokens agree");
}

/// Every element names a distinct parameter, and the shared ones are the
/// code-system parameters and the audit source.
#[test]
fn every_element_names_its_own_parameter() {
    let parameters: BTreeSet<&str> = ELEMENTS.iter().map(|e| e.parameter()).collect();
    assert_eq!(parameters.len(), ELEMENTS.len());
    assert!(!parameters.contains(ADDRESS));
    let shared: Vec<&str> = ELEMENTS
        .iter()
        .filter(|e| e.shared())
        .map(|e| e.parameter())
        .collect();
    assert_eq!(
        shared,
        [
            "source.identifier",
            "entity-type",
            "entity-role",
            "type",
            "subtype"
        ]
    );
}

/// The tokens of a document are its nodes under each parameter, with the
/// system kept apart from its absence.
#[test]
fn a_document_yields_a_token_per_node() {
    let document = serde_json::json!({
        "type": {"system": "http://terminology.hl7.org/CodeSystem/audit-event-type", "code": "rest"},
        "subtype": [{"system": "urn:openehr:its-rest:operation", "code": "composition_get"}],
        "agent": [
            {"who": {"identifier": {"value": "alice"}}, "network": {"address": "10.0.0.9"}}
        ],
        "entity": [{
            "role": {"system": "http://terminology.hl7.org/CodeSystem/object-role", "code": "1"},
            "what": {"identifier": {"value": "patient-42"}}
        }]
    });
    let event = AuditEvent::new(
        crate::system_log::event::EventActionCode::Read,
        crate::system_log::event::ObjectClass::Composition,
        crate::system_log::event::EventOutcome::Success,
    );
    let tokens = document_tokens(&document, &event);
    let token = |parameter, system: Option<&str>, code: &str| SearchToken {
        parameter,
        system: system.map(str::to_owned),
        code: Some(code.to_owned()),
    };
    for expected in [
        token(
            "type",
            Some("http://terminology.hl7.org/CodeSystem/audit-event-type"),
            "rest",
        ),
        token(
            "subtype",
            Some("urn:openehr:its-rest:operation"),
            "composition_get",
        ),
        token("agent.identifier", None, "alice"),
        token("address", None, "10.0.0.9"),
        token("patient.identifier", None, "patient-42"),
        token("entity.identifier", None, "patient-42"),
        token(
            "entity-role",
            Some("http://terminology.hl7.org/CodeSystem/object-role"),
            "1",
        ),
    ] {
        assert!(tokens.contains(&expected), "{expected:?} in {tokens:?}");
    }
    assert_eq!(tokens.len(), 7, "{tokens:?}");
}

/// An `entity.identifier` carrying the event's request id or resource id
/// becomes the column token of its system, with no code; any other stays.
#[test]
fn a_request_id_and_a_resource_id_become_column_tokens() {
    use crate::system_log::event::{EventActionCode, EventOutcome, ObjectClass};

    let document = serde_json::json!({"entity": [
        {"what": {"identifier": {"value": "req-7"}}},
        {"what": {"identifier": {"system": "urn:openehr:object-id", "value": "8fa1::ferroehr::2"}}},
        {"what": {"identifier": {"value": "patient-42"}}}
    ]});
    let mut event = AuditEvent::new(
        EventActionCode::Create,
        ObjectClass::Composition,
        EventOutcome::Success,
    );
    event.request_id = Some("req-7".to_owned());
    event.object_id = Some("8fa1::ferroehr::2".to_owned());
    let tokens: Vec<SearchToken> = document_tokens(&document, &event).into_iter().collect();
    let token = |parameter, system: Option<&str>, code: Option<&str>| SearchToken {
        parameter,
        system: system.map(str::to_owned),
        code: code.map(str::to_owned),
    };
    assert_eq!(
        tokens,
        [
            token("entity.identifier", None, Some("patient-42")),
            token("entity.identifier=request_id", None, None),
            token(
                "entity.identifier=resource_id",
                Some("urn:openehr:object-id"),
                None
            ),
        ]
    );
    assert!(AuditElement::shares("entity.identifier=request_id"));
    assert!(AuditElement::shares("entity.identifier=resource_id"));
    assert!(!AuditElement::shares("entity.identifier"));
}

/// Whether a backend of the test database waits for another transaction.
async fn waiting_on_a_transaction(pool: &PgPool) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid \
         WHERE NOT l.granted AND l.locktype = 'transactionid' \
         AND a.datname = current_database())",
    )
    .fetch_one(pool)
    .await
    .expect("pg_locks reads")
}

/// Waits until a backend of the test database waits for another transaction.
async fn until_waiting(pool: &PgPool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !waiting_on_a_transaction(pool).await {
        assert!(
            std::time::Instant::now() < deadline,
            "the second writer waits for the first"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// A token another writer stores while this writer stores it too, committed
/// once this writer's insert waits on it, is answered with that writer's row
/// by the one statement (#6222, #6633).
#[tokio::test]
async fn a_token_stored_by_another_writer_at_once_is_its_row() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let mut held = acquire(&pool).await.expect("the first writer");
    let mut first = sqlx::Connection::begin(&mut *held)
        .await
        .expect("the first writer's transaction");
    let stored: i32 = sqlx::query_scalar(
        "INSERT INTO audit.audit_search_token (parameter, system, code, digest) \
         VALUES ('purpose', 'urn:example:race', 'one', \
                 audit.search_token_digest('purpose', 'urn:example:race', 'one')) RETURNING id",
    )
    .fetch_one(&mut *first)
    .await
    .expect("the first writer stores the token");
    let second = tokio::spawn({
        let pool = pool.clone();
        async move {
            let mut conn = acquire(&pool).await.expect("the second writer");
            let records = vec![BTreeSet::from([SearchToken {
                parameter: "purpose",
                system: Some("urn:example:race".to_owned()),
                code: Some("one".to_owned()),
            }])];
            record_tokens(&mut conn, records).await
        }
    });
    until_waiting(&pool).await;
    // NOTE: our own design (#5762), a test's writer of the audit store, which no request makes.
    first.commit().await.expect("the first writer commits");
    let texts = second
        .await
        .expect("the second writer settles")
        .expect("the second writer reads the token");
    assert_eq!(
        texts,
        vec![format!("{{{stored}}}")],
        "the first writer's row"
    );
}

/// A shared set another writer stores while this writer stores it too is
/// answered with that writer's row by the one statement (#6222, #6633).
#[tokio::test]
async fn a_set_stored_by_another_writer_at_once_is_its_row() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let records = || {
        vec![BTreeSet::from([
            SearchToken {
                parameter: "type",
                system: Some("urn:example:race".to_owned()),
                code: Some("rest".to_owned()),
            },
            SearchToken {
                parameter: "subtype",
                system: Some("urn:example:race".to_owned()),
                code: Some("read".to_owned()),
            },
        ])]
    };
    let mut held = acquire(&pool).await.expect("the first writer");
    let mut first = sqlx::Connection::begin(&mut *held)
        .await
        .expect("the first writer's transaction");
    let stored = record_tokens(&mut first, records())
        .await
        .expect("the first writer stores the set");
    let second = tokio::spawn({
        let pool = pool.clone();
        async move {
            let mut conn = acquire(&pool).await.expect("the second writer");
            record_tokens(&mut conn, records()).await
        }
    });
    until_waiting(&pool).await;
    // NOTE: our own design (#5762), a test's writer of the audit store, which no request makes.
    first.commit().await.expect("the first writer commits");
    let texts = second
        .await
        .expect("the second writer settles")
        .expect("the second writer reads the set");
    assert!(
        stored.first().is_some_and(|text| text.starts_with("{-")),
        "a shared set: {stored:?}"
    );
    assert_eq!(texts, stored, "the first writer's row");
}

/// The test's gate: a trigger that holds each statement of the test database
/// before its second token insert until the gate is open, so two statements
/// each hold their first new token when they go on.
const GATE: [&str; 2] = [
    "CREATE FUNCTION audit.test_token_gate() RETURNS trigger LANGUAGE plpgsql AS $$ \
     DECLARE n integer := coalesce(nullif(current_setting('test.token_rows', true), ''), '0')::integer; \
     BEGIN \
       PERFORM set_config('test.token_rows', (n + 1)::text, true); \
       IF n = 1 THEN PERFORM pg_advisory_xact_lock_shared(7268); END IF; \
       RETURN NEW; \
     END $$",
    "CREATE TRIGGER test_token_gate BEFORE INSERT ON audit.audit_search_token \
     FOR EACH ROW EXECUTE FUNCTION audit.test_token_gate()",
];

/// How many backends of the test database wait at the gate or for another
/// transaction.
async fn parked(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid \
         WHERE NOT l.granted AND l.locktype IN ('advisory', 'transactionid') \
         AND a.datname = current_database()",
    )
    .fetch_one(pool)
    .await
    .expect("pg_locks reads")
}

/// The search tokens of one record, `address` and `purpose` in one system,
/// stored on a connection of `pool` whose planner may not use `strategy`.
async fn stored_without(pool: &PgPool, strategy: &str) -> Result<Vec<String>, AuditError> {
    let mut held = acquire(pool).await.expect("a writer's connection");
    let mut tx = sqlx::Connection::begin(&mut *held)
        .await
        .expect("the writer's transaction");
    sqlx::query("SELECT set_config($1, 'off', true)")
        .bind(strategy)
        .execute(&mut *tx)
        .await
        .expect("the planner setting");
    let records = vec![BTreeSet::from(["address", "purpose"].map(|parameter| {
        SearchToken {
            parameter,
            system: Some("urn:example:deadlock".to_owned()),
            code: Some("x".to_owned()),
        }
    }))];
    let texts = record_tokens(&mut tx, records).await?;
    // NOTE: our own design (#5762), a test's writer of the audit store, which no request makes.
    tx.commit().await.expect("the writer commits");
    Ok(texts)
}

/// Two statements whose plans produce the same new tokens in opposite orders,
/// a sort by parameter and a hash aggregate by bucket, each go on while the
/// other holds its first token, and both answer with the same rows: they
/// insert in one order, so neither waits for a row the other inserts next
/// (#7268).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_token_writers_of_different_plans_do_not_deadlock() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    for statement in GATE {
        sqlx::query(statement)
            .execute(&pool)
            .await
            .expect("the test's gate");
    }
    let mut gate = acquire(&pool).await.expect("the gate's connection");
    sqlx::query("SELECT pg_advisory_lock(7268)")
        .execute(&mut *gate)
        .await
        .expect("the gate closes");
    let sorted = tokio::spawn({
        let pool = pool.clone();
        async move { stored_without(&pool, "enable_hashagg").await }
    });
    let hashed = tokio::spawn({
        let pool = pool.clone();
        async move { stored_without(&pool, "enable_sort").await }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while parked(&pool).await < 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "both writers reach the gate or wait for each other"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    sqlx::query("SELECT pg_advisory_unlock(7268)")
        .execute(&mut *gate)
        .await
        .expect("the gate opens");
    let sorted = sorted
        .await
        .expect("the sorting writer settles")
        .expect("the sorting writer stores its tokens");
    let hashed = hashed
        .await
        .expect("the hashing writer settles")
        .expect("the hashing writer stores its tokens");
    assert_eq!(sorted, hashed, "both writers name the same rows");
}
