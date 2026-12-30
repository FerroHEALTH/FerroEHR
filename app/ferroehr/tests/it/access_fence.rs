// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fences (#6851, #6854): which change of the binding side table
//! raises whose fence, that one party's fence locks no other party's, the
//! digest the clinical database knows a party by, the copy and its
//! reconciliation after a crash, the wait for the clinical transactions in
//! flight, and the mode row only the service sets. No openEHR spec governs
//! the copies or their fences: our own design.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ferroehr::db::domain::{Domain, DomainPools};
use ferroehr::service::FerroEhrService;
use sqlx::PgPool;
use uuid::Uuid;

/// The sentinel party, which every decision checks.
const SENTINEL: Uuid = Uuid::nil();

/// The party pool and a service over the shared database `pool`.
fn shared(pool: &PgPool) -> (PgPool, FerroEhrService) {
    let pools = DomainPools::from_shared(pool);
    (pools.party.clone(), FerroEhrService::new(&pools))
}

/// The fences the clinical database has not seen, by party, with each
/// revision.
async fn uncopied(party: &PgPool) -> Vec<(Uuid, i64)> {
    sqlx::query_as(
        "SELECT party_id, revision FROM access_fence_party \
         WHERE copied < revision ORDER BY party_id",
    )
    .fetch_all(party)
    .await
    .expect("the uncopied fences")
}

/// The parties whose fences `sql`, run in one transaction on `party`,
/// raised, sorted.
async fn noted(party: &PgPool, sql: &[String]) -> Vec<Uuid> {
    let mut conn = ferroehr::db::acquire::acquire(party)
        .await
        .expect("a connection");
    let mut tx = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("a transaction");
    let xact: String = sqlx::query_scalar("SELECT pg_current_xact_id()::text")
        .fetch_one(&mut *tx)
        .await
        .expect("the transaction id");
    for statement in sql {
        sqlx::query(sqlx::AssertSqlSafe(statement.clone()))
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    tx.commit().await.expect("committed");
    sqlx::query_scalar(
        "SELECT party_id FROM access_fence_party WHERE xact = $1::xid8 ORDER BY party_id",
    )
    .bind(xact)
    .fetch_all(party)
    .await
    .expect("the parties fenced")
}

/// `parties`, sorted.
fn sorted(mut parties: Vec<Uuid>) -> Vec<Uuid> {
    parties.sort();
    parties
}

/// Every change a copy is read by notes the parties the copies key it by,
/// and the changes no party names note the sentinel.
#[tokio::test]
async fn each_narrowing_change_fences_the_parties_its_copies_are_read_by() {
    let db = testkit::db().await.expect("testkit database");
    let (party, _svc) = shared(&db.pool());
    let [a, b, c] = [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()];
    let cases: Vec<(&str, Vec<String>, Vec<Uuid>)> = vec![
        (
            "a ROLE's capability (grants, roles, scopes): its performer",
            vec![
                format!(
                    "INSERT INTO binding_capability (role_id, ordinal, operation, performer_id, \
                 lifecycle_state, role_validity, validity) \
                 VALUES ('{c}', 0, 'hold_scopes', '{a}', '532', '[,]', '[,]')"
                ),
                format!("DELETE FROM binding_capability WHERE role_id = '{c}'"),
            ],
            vec![a],
        ),
        (
            "a client ACTOR's client row: the ACTOR and its provider",
            vec![
                format!(
                    "INSERT INTO binding_client (party_id, issuer, client_id, lifecycle_state, \
                     provider_id) VALUES ('{a}', 'https://idp.example', 'c1', '532', '{b}')"
                ),
                format!("UPDATE binding_client SET lifecycle_state = '553' WHERE party_id = '{a}'"),
            ],
            vec![a, b],
        ),
        (
            "an ORGANISATION's provider identifier: the ORGANISATION",
            vec![format!(
                "INSERT INTO binding_provider (party_id, issuer, id) VALUES ('{a}', 'urn:x', '1')"
            )],
            vec![a],
        ),
        (
            "a role caller fact: the party it is about",
            vec![format!(
                "INSERT INTO binding_caller_fact (holder_id, ordinal, kind, party_id, \
                 terminology_id, code_string, lifecycle_state, role_validity, validity) \
                 VALUES ('{c}', 0, 'role', '{a}', 'urn:roles', 'NURSE', '532', '[,]', '[,]')"
            )],
            vec![a],
        ),
        (
            "an organisation type: the ORGANISATION",
            vec![format!(
                "INSERT INTO binding_caller_fact (holder_id, ordinal, kind, party_id, \
                 terminology_id, code_string, lifecycle_state, role_validity, validity) \
                 VALUES ('{a}', 0, 'organisation_type', '{a}', 'urn:types', 'HOSP', '532', \
                 '[,]', '[,]')"
            )],
            vec![a],
        ),
        (
            "a membership caller fact: the member and the GROUP",
            vec![format!(
                "INSERT INTO binding_caller_fact (holder_id, ordinal, kind, party_id, target_id, \
                 lifecycle_state, role_validity, validity) \
                 VALUES ('{a}', 0, 'member_of', '{a}', '{b}', '532', '[,]', '[,]')"
            )],
            vec![a, b],
        ),
        (
            "a care relationship: the subject and the carer",
            vec![format!(
                "INSERT INTO binding_caller_fact (holder_id, ordinal, kind, party_id, target_id, \
                 target_kind, terminology_id, code_string, provider_issuer, provider_id, \
                 lifecycle_state, role_validity, validity) \
                 VALUES ('{c}', 0, 'under_care_of', '{a}', '{b}', 'GROUP', 'urn:care', 'GP', \
                 'urn:x', '1', '532', '[,]', '[,]')"
            )],
            vec![a, b],
        ),
        (
            "a kinship: both persons",
            vec![format!(
                "INSERT INTO binding_caller_fact (holder_id, ordinal, kind, party_id, target_id, \
                 terminology_id, code_string, lifecycle_state, role_validity, validity) \
                 VALUES ('{c}', 0, 'related_to', '{a}', '{b}', 'urn:kin', 'MTH', '532', \
                 '[,]', '[,]')"
            )],
            vec![a, b],
        ),
        (
            "a record subject: the PERSON declaring it",
            vec![format!(
                "INSERT INTO binding_record_subject (holder_id, ordinal, namespace, subject_id, \
                 lifecycle_state) VALUES ('{a}', 0, 'urn:ns', 's1', '532')"
            )],
            vec![a],
        ),
        (
            "a patient identifier: the PERSON carrying it",
            vec![format!(
                "INSERT INTO binding_patient_identifier (holder_id, ordinal, issuer, \
                 identifier_type, value, lifecycle_state) \
                 VALUES ('{a}', 0, 'urn:mrn', '', '42', '532')"
            )],
            vec![a],
        ),
        (
            "a login binding removed: its PERSON",
            vec![
                format!(
                    "INSERT INTO binding_identifier (party_id, selector, issuer, identifier_type, \
                     value, lifecycle_state, folded) \
                     VALUES ('{a}', 'key', 'urn:login', 'login', 'bob', '532', 'bob')"
                ),
                format!("UPDATE binding_identifier SET retired_at = now() WHERE party_id = '{a}'"),
            ],
            vec![a],
        ),
        (
            "a GROUP membership: the member and the GROUP",
            vec![format!(
                "INSERT INTO binding_membership (group_id, member_id) VALUES ('{b}', '{a}')"
            )],
            vec![a, b],
        ),
        (
            "a representation: the representative and the subject",
            vec![format!(
                "INSERT INTO binding_representation (representative_id, subject_id, validity, \
                 relationship_id, basis_terminology, basis_code, provider_issuer, provider_id) \
                 VALUES ('{a}', '{b}', '{{[,]}}', '{c}', 'urn:basis', 'LEGAL', 'urn:x', '1')"
            )],
            vec![a, b],
        ),
        (
            "a key space change: the sentinel",
            vec![
                "INSERT INTO binding_key_space (issuer, state) VALUES ('urn:k', 'pending')"
                    .to_owned(),
            ],
            vec![SENTINEL],
        ),
        (
            "a TRUNCATE: the sentinel",
            vec!["TRUNCATE binding_membership".to_owned()],
            vec![SENTINEL],
        ),
        (
            "once a transaction noted the sentinel, nothing more",
            vec![
                "INSERT INTO binding_key_space (issuer, state) VALUES ('urn:k2', 'pending')"
                    .to_owned(),
                format!(
                    "INSERT INTO binding_membership (group_id, member_id) VALUES ('{b}', '{c}')"
                ),
            ],
            vec![SENTINEL],
        ),
    ];
    for (case, sql, fenced) in cases {
        assert_eq!(noted(&party, &sql).await, sorted(fenced), "{case}");
    }
}

/// A change raises its party's fence to the next revision and its own
/// transaction under that party's row lock alone: a change of another party
/// commits while it is open.
#[tokio::test]
async fn one_partys_fence_locks_no_other_partys() {
    let db = testkit::db().await.expect("testkit database");
    let (party, _svc) = shared(&db.pool());
    let fence = |id: Uuid| {
        let party = party.clone();
        async move {
            sqlx::query_as::<_, (i64, String)>(
                "SELECT revision, xact::text FROM access_fence_party WHERE party_id = $1",
            )
            .bind(id)
            .fetch_optional(&party)
            .await
            .expect("the fence")
        }
    };
    let insert = "INSERT INTO binding_caller_fact (holder_id, ordinal, kind, party_id, \
                  terminology_id, code_string, lifecycle_state, role_validity, validity) \
                  VALUES (uuidv7(), 0, 'role', $1, 'urn:roles', 'NURSE', '532', '[,]', '[,]')";
    let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
    let mut open_conn = ferroehr::db::acquire::acquire(&party)
        .await
        .expect("a connection");
    let mut open = sqlx::Connection::begin(&mut *open_conn)
        .await
        .expect("a transaction");
    sqlx::query(insert)
        .bind(a)
        .execute(&mut *open)
        .await
        .expect("a's change, open");
    let mut other_conn = ferroehr::db::acquire::acquire(&party)
        .await
        .expect("another connection");
    let mut other = sqlx::Connection::begin(&mut *other_conn)
        .await
        .expect("another transaction");
    sqlx::query("SET LOCAL lock_timeout = '200ms'")
        .execute(&mut *other)
        .await
        .expect("a short lock timeout");
    sqlx::query(insert)
        .bind(b)
        .execute(&mut *other)
        .await
        .expect("b's change waits on no lock of a");
    other.commit().await.expect("b's change commits");
    open.commit().await.expect("a's change commits");
    let (first, xact) = fence(a).await.expect("a's fence");
    assert_eq!(first, 1, "a first fence");
    sqlx::query(insert)
        .bind(a)
        .execute(&party)
        .await
        .expect("a's second change");
    let (second, later) = fence(a).await.expect("a's fence");
    assert_eq!(second, 2, "the next revision");
    assert_ne!(later, xact, "the newest change's transaction");
}

/// The digest the party store computes for a party is the HMAC-SHA256 the
/// service computes under the same key, truncated to 16 bytes, and the
/// sentinel's is 16 zero bytes.
#[tokio::test]
async fn the_store_and_the_service_compute_one_digest() {
    let db = testkit::db().await.expect("testkit database");
    let (party, svc) = shared(&db.pool());
    let key = svc
        .grants()
        .load_fence()
        .await
        .expect("the key")
        .key
        .clone();
    for id in [
        Uuid::now_v7(),
        Uuid::from_u128(0x0123_4567_89ab_cdef_fedc_ba98_7654_3210),
        Uuid::max(),
    ] {
        let stored: Vec<u8> = sqlx::query_scalar("SELECT access_fence_digest($1)")
            .bind(id)
            .fetch_one(&party)
            .await
            .expect("the digest");
        assert_eq!(stored, key.digest(id), "{id}");
    }
    let sentinel: Vec<u8> = sqlx::query_scalar("SELECT access_fence_digest($1)")
        .bind(SENTINEL)
        .fetch_one(&party)
        .await
        .expect("the sentinel's digest");
    assert_eq!(sentinel, ferroehr::party_binding::fence::SENTINEL.to_vec());
}

/// The fence a change left in the party store, as a crash between the
/// party commit and its copy leaves it, is raised by the reconciler; a copy
/// stopped between the clinical write and its note is copied again, and no
/// fence is ever lowered.
#[tokio::test]
async fn the_reconciler_raises_what_a_crash_left() {
    let clinical_db = testkit::db().await.expect("testkit database");
    let party_db = testkit::db().await.expect("testkit database");
    let pools = DomainPools {
        clinical: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Clinical),
        party: ferroehr::db::domain_pool_from(&party_db.pool(), Domain::Party),
        audit: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Audit),
    };
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let svc = Arc::new(
        FerroEhrService::new(&pools).with_after_fence_copy_seam(move || {
            let stopping = Arc::clone(&stopping);
            async move {
                if stopping.load(Ordering::Acquire) {
                    std::future::pending::<()>().await;
                }
            }
        }),
    );
    svc.prepare_fences().await.expect("the fences prepare");
    let key = svc
        .grants()
        .load_fence()
        .await
        .expect("the key")
        .key
        .clone();
    let member = Uuid::now_v7();
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(member)
        .execute(&pools.party)
        .await
        .expect("a change no request answered");
    let fence = |id: Uuid| {
        let key = key.digest(id);
        let clinical = pools.clinical.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT revision FROM access_fence WHERE key = $1")
                .bind(key)
                .fetch_optional(&clinical)
                .await
                .expect("the fence")
        }
    };
    assert_eq!(
        fence(member).await,
        None,
        "the crash left the fence unraised"
    );
    let left = uncopied(&pools.party).await;
    assert!(!left.is_empty(), "and uncopied in the party store");

    stop.store(true, Ordering::Release);
    let stopped = tokio::spawn({
        let svc = Arc::clone(&svc);
        async move { svc.raise_fences().await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    stopped.abort();
    let raised = fence(member).await.expect("the copy raised the fence");
    assert_eq!(
        uncopied(&pools.party).await,
        left,
        "the copy stopped before it noted them copied"
    );

    stop.store(false, Ordering::Release);
    svc.raise_fences().await.expect("the reconciler runs");
    assert_eq!(fence(member).await, Some(raised), "copied again, unchanged");
    assert!(uncopied(&pools.party).await.is_empty(), "and noted copied");

    sqlx::query("UPDATE access_fence SET revision = revision + 100 WHERE key = $1")
        .bind(key.digest(member))
        .execute(&pools.clinical)
        .await
        .expect("a higher fence");
    sqlx::query("UPDATE binding_membership SET retired_at = now() WHERE member_id = $1")
        .bind(member)
        .execute(&pools.party)
        .await
        .expect("a second change");
    svc.raise_fences().await.expect("the reconciler runs");
    assert_eq!(
        fence(member).await,
        Some(raised + 100),
        "a copy never lowers a fence"
    );
}

/// A change answers only once every clinical transaction in flight when its
/// fence was raised has ended, and answers `503` when the clinical
/// `statement_timeout` passes first.
#[tokio::test]
async fn a_change_answers_after_the_clinical_transactions_in_flight() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = Arc::new(FerroEhrService::new(&DomainPools::from_shared(&pool)));
    svc.prepare_fences().await.expect("the fences prepare");
    let pools = DomainPools::from_shared(&pool);
    let mut in_flight_conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    let mut in_flight = sqlx::Connection::begin(&mut *in_flight_conn)
        .await
        .expect("a commit in flight");
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *in_flight)
        .await
        .expect("its snapshot held to its end, as a running statement holds its own");
    let _snapshot: i64 = sqlx::query_scalar("SELECT count(*) FROM access_fence")
        .fetch_one(&mut *in_flight)
        .await
        .expect("its snapshot, taken before the fence");
    sqlx::query("SELECT pg_current_xact_id()")
        .execute(&mut *in_flight)
        .await
        .expect("it writes");
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(Uuid::now_v7())
        .execute(&pools.party)
        .await
        .expect("the withdrawal commits its fence");
    let answering = tokio::spawn({
        let svc = Arc::clone(&svc);
        async move { svc.answer_fences().await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !answering.is_finished(),
        "the withdrawal does not answer while the commit is in flight"
    );
    in_flight.commit().await.expect("the commit lands");
    answering
        .await
        .expect("the answer task")
        .expect("then the withdrawal answers");

    let mut short = ferroehr::db::DbConfig::new(db.url());
    short.statement_timeout = ferrohealth_config::units::Duration::from_millis(300);
    let bounded = Arc::new(FerroEhrService::new(
        &ferroehr::db::connect_domains(&short)
            .await
            .expect("pools under a short statement timeout"),
    ));
    let mut stuck_conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    let mut stuck = sqlx::Connection::begin(&mut *stuck_conn)
        .await
        .expect("a commit that does not end");
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *stuck)
        .await
        .expect("its snapshot held");
    let _held: i64 = sqlx::query_scalar("SELECT count(*) FROM access_fence")
        .fetch_one(&mut *stuck)
        .await
        .expect("its snapshot");
    let error = bounded.answer_fences().await.expect_err("the bound passes");
    assert!(
        matches!(error, ferroehr::error::ServiceError::Overloaded(_)),
        "a retryable 503: {error:?}"
    );
    stuck.rollback().await.expect("rolled back");
}

/// A change's answer does not wait for an AQL read running beside it, which
/// lands no write, and still waits for a running statement without the read
/// mark and for a marked one inside a transaction that wrote (#7643).
#[tokio::test]
async fn a_change_answers_without_waiting_for_an_aql_read_in_flight() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = Arc::new(FerroEhrService::new(&DomainPools::from_shared(&pool)));
    svc.prepare_fences().await.expect("the fences prepare");
    let pools = DomainPools::from_shared(&pool);
    let mark = ferroehr::aql::exec::READ_MARK;
    let running = |sql: String| {
        let clinical = pools.clinical.clone();
        tokio::spawn(async move {
            let mut conn = ferroehr::db::acquire::acquire(&clinical)
                .await
                .expect("a connection");
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&mut *conn)
                .await
                .expect("the statement runs to its end");
        })
    };
    let started = |svc: &Arc<FerroEhrService>| {
        let svc = Arc::clone(svc);
        tokio::spawn(async move { svc.answer_fences().await })
    };

    let read = running(format!("{mark}SELECT pg_sleep(3)"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answered = std::time::Instant::now();
    svc.answer_fences()
        .await
        .expect("the change answers while the read runs");
    assert!(
        answered.elapsed() < Duration::from_millis(1500) && !read.is_finished(),
        "the answer does not wait for the AQL read: {:?}",
        answered.elapsed()
    );
    read.await.expect("the read ends");

    let unmarked = running("SELECT pg_sleep(1.5)".to_owned());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answering = started(&svc);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !answering.is_finished(),
        "the answer waits for a running statement without the mark"
    );
    unmarked.await.expect("the statement ends");
    answering
        .await
        .expect("the answer task")
        .expect("then the change answers");

    let clinical = pools.clinical.clone();
    let marked_in_written = tokio::spawn(async move {
        let mut conn = ferroehr::db::acquire::acquire(&clinical)
            .await
            .expect("a connection");
        let mut written = sqlx::Connection::begin(&mut *conn)
            .await
            .expect("a transaction");
        sqlx::query("SELECT pg_current_xact_id()")
            .execute(&mut *written)
            .await
            .expect("it holds a transaction id");
        sqlx::query(sqlx::AssertSqlSafe(format!("{mark}SELECT pg_sleep(1.5)")))
            .execute(&mut *written)
            .await
            .expect("the marked statement runs");
        written.commit().await.expect("the commit lands");
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answering = started(&svc);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !answering.is_finished(),
        "the answer waits for a marked statement of a transaction that holds an id"
    );
    marked_in_written.await.expect("the transaction ends");
    answering
        .await
        .expect("the answer task")
        .expect("then the change answers");
}

/// The party roles cannot write the mode row, nor change a key, except
/// through the function the service calls at boot.
#[tokio::test]
async fn only_the_boot_sets_the_mode() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let mut conn = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("a connection");
    sqlx::query("SET ROLE ferroehr_party")
        .execute(&mut *conn)
        .await
        .expect("the party writer");
    for refused in [
        "UPDATE party.access_fence_mode SET door = true",
        "DELETE FROM party.access_fence_key",
        "UPDATE party.access_fence_key SET key = key",
    ] {
        let error = sqlx::query(refused)
            .execute(&mut *conn)
            .await
            .expect_err(refused);
        assert_eq!(
            error
                .as_database_error()
                .and_then(sqlx::error::DatabaseError::code)
                .as_deref(),
            Some("42501"),
            "{refused}: {error}"
        );
    }
    let door: bool =
        sqlx::query_scalar("SELECT party.access_fence_set_mode('elsewhere', 'elsewhere', 0)")
            .fetch_one(&mut *conn)
            .await
            .expect("the function sets it");
    assert!(!door, "only to what the clinical database it was given is");
}

/// Where the domains share a database and the service set the door mode, a
/// party commit raises its fences in its own transaction and leaves no row
/// to copy.
#[tokio::test]
async fn a_shared_database_raises_the_fence_in_the_party_commit() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let svc = FerroEhrService::new(&pools);
    svc.prepare_fences().await.expect("the fences prepare");
    let member = Uuid::now_v7();
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(member)
        .execute(&pools.party)
        .await
        .expect("a change");
    let raised: Option<i64> =
        sqlx::query_scalar("SELECT revision FROM access_fence WHERE key = $1")
            .bind(
                svc.grants()
                    .load_fence()
                    .await
                    .expect("the key")
                    .key
                    .clone()
                    .digest(member),
            )
            .fetch_optional(&pools.clinical)
            .await
            .expect("the fence");
    let committed: i64 =
        sqlx::query_scalar("SELECT revision FROM access_fence_party WHERE party_id = $1")
            .bind(member)
            .fetch_one(&pools.party)
            .await
            .expect("the party's fence");
    assert_eq!(raised, Some(committed), "raised at the party's revision");
    assert!(
        uncopied(&pools.party).await.is_empty(),
        "nothing left to copy"
    );
}

/// A clinical session left idle in a transaction that holds an old snapshot
/// delays a change's answer only until the pools' idle bound, the
/// `statement_timeout`, ends it, and the change then answers.
#[tokio::test]
async fn a_session_stuck_idle_in_a_transaction_is_ended_by_the_idle_bound() {
    let db = testkit::db().await.expect("testkit database");
    let mut short = ferroehr::db::DbConfig::new(db.url());
    short.statement_timeout = ferrohealth_config::units::Duration::from_millis(1000);
    let pools = ferroehr::db::connect_domains(&short)
        .await
        .expect("pools under a short statement timeout");
    let svc = Arc::new(FerroEhrService::new(&pools));
    svc.answer_fences().await.expect("nothing in flight");
    let mut idle_conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    let mut idle = sqlx::Connection::begin(&mut *idle_conn)
        .await
        .expect("a transaction");
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *idle)
        .await
        .expect("its snapshot held");
    let _held: i64 = sqlx::query_scalar("SELECT count(*) FROM access_fence")
        .fetch_one(&mut *idle)
        .await
        .expect("its snapshot");
    let started = std::time::Instant::now();
    let answering = tokio::spawn({
        let svc = Arc::clone(&svc);
        async move { svc.answer_fences().await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !answering.is_finished(),
        "a change does not answer while the idle session holds its snapshot"
    );
    answering
        .await
        .expect("the answer task")
        .expect("once the idle bound ended the session, the change answers");
    assert!(
        started.elapsed() < Duration::from_millis(2500),
        "within the idle bound: {:?}",
        started.elapsed()
    );
    assert!(
        sqlx::query("SELECT 1").execute(&mut *idle).await.is_err(),
        "the server ended the idle session"
    );
}

/// A READ COMMITTED clinical transaction that has written and not committed
/// holds no snapshot between its statements, only its transaction id; a
/// change's answer still waits for it, since its commit lands after the
/// fence without its next statement having read it.
#[tokio::test]
async fn a_change_answers_after_a_written_read_committed_transaction() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = Arc::new(FerroEhrService::new(&DomainPools::from_shared(&pool)));
    svc.prepare_fences().await.expect("the fences prepare");
    let pools = DomainPools::from_shared(&pool);
    let mut written_conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    let mut written = sqlx::Connection::begin(&mut *written_conn)
        .await
        .expect("a guarded commit's transaction");
    sqlx::query(
        "INSERT INTO access_fence (key, revision, xact, epoch, epoch_order) \
         VALUES ('\\x01010101010101010101010101010101', 1, pg_current_xact_id(), 0, 0)",
    )
    .execute(&mut *written)
    .await
    .expect("its write, before its last statements and its commit");
    let answering = tokio::spawn({
        let svc = Arc::clone(&svc);
        async move { svc.answer_fences().await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !answering.is_finished(),
        "the withdrawal does not answer while the written transaction is open"
    );
    written.commit().await.expect("the commit lands");
    answering
        .await
        .expect("the answer task")
        .expect("then the withdrawal answers");
}

/// A new key generation moves the epoch and raises the sentinel: a decision
/// checked under the old key's epoch is refused, a service forgets its key
/// on that refusal, and under the new epoch the check passes.
#[tokio::test]
async fn a_new_key_refuses_decisions_under_the_old_one() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let svc = FerroEhrService::new(&pools);
    svc.prepare_fences().await.expect("the fences prepare");
    let old = svc.grants().load_fence().await.expect("the key");
    sqlx::query(
        "INSERT INTO party.access_fence_key (generation, key, inner_pad, outer_pad) \
         SELECT 2, sha256(k.key), k.inner_pad, k.outer_pad FROM party.access_fence_key k \
         WHERE k.generation = 1",
    )
    .execute(&pool)
    .await
    .expect("a new key generation");
    let snapshot = |pool: PgPool| async move {
        let text: String = sqlx::query_scalar("SELECT pg_current_snapshot()::text")
            .fetch_one(&pool)
            .await
            .expect("a snapshot after the new key");
        Arc::new(
            text.parse::<ferroehr::db::snapshot::Snapshot>()
                .expect("a snapshot"),
        )
    };
    let mut conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    let held = |epoch: i64, snapshot| ferroehr::storage::version_repo::fence::FenceHeld {
        snapshot,
        keys: Vec::new(),
        epoch,
    };
    let digest: Vec<u8> = sqlx::query_scalar("SELECT party.access_fence_digest($1)")
        .bind(Uuid::from_u128(7))
        .fetch_one(&pool)
        .await
        .expect("a digest");
    assert_eq!(
        digest,
        old.key.digest(Uuid::from_u128(7)),
        "until the epoch moves, the store digests under the old key"
    );
    assert!(
        ferroehr::storage::version_repo::fence::check(
            &mut conn,
            &held(old.epoch, snapshot(pool.clone()).await)
        )
        .await
        .expect("the check"),
        "until the epoch moves, a decision under the old key passes"
    );
    svc.raise_fences()
        .await
        .expect("the next round moves the epoch to the new key");
    assert!(
        !ferroehr::storage::version_repo::fence::check(
            &mut conn,
            &held(old.epoch, snapshot(pool.clone()).await)
        )
        .await
        .expect("the check"),
        "a decision under the old key's epoch is refused"
    );
    svc.grants().forget_fence();
    let new = svc.grants().load_fence().await.expect("the new key");
    assert_ne!(new.epoch, old.epoch, "a new key starts a new epoch");
    assert_ne!(
        new.key.digest(Uuid::from_u128(7)),
        old.key.digest(Uuid::from_u128(7)),
        "the key read again is the new one"
    );
    assert!(
        ferroehr::storage::version_repo::fence::check(
            &mut conn,
            &held(new.epoch, snapshot(pool.clone()).await)
        )
        .await
        .expect("the check"),
        "a decision under the new epoch, after the new key, passes"
    );
}

/// The fences of an epoch replace the clinical rows of another, as a
/// restored store's do with its counters rewound, whatever their revisions,
/// and an old epoch's fence of another party never refuses.
#[tokio::test]
async fn a_restored_party_store_is_not_shadowed_by_old_fences() {
    let clinical_db = testkit::db().await.expect("testkit database");
    let party_db = testkit::db().await.expect("testkit database");
    let pools = DomainPools {
        clinical: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Clinical),
        party: ferroehr::db::domain_pool_from(&party_db.pool(), Domain::Party),
        audit: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Audit),
    };
    let svc = FerroEhrService::new(&pools);
    svc.prepare_fences().await.expect("the fences prepare");
    let state = svc.grants().load_fence().await.expect("the key");
    let lost = state.epoch.wrapping_sub(1);
    let (member, other) = (Uuid::now_v7(), Uuid::now_v7());
    for (party, revision) in [(member, 5_i64), (other, 7)] {
        sqlx::query(
            "INSERT INTO access_fence (key, revision, xact, epoch, epoch_order) \
             VALUES ($1, $2, '99999999'::xid8, $3, 0)",
        )
        .bind(state.key.digest(party))
        .bind(revision)
        .bind(lost)
        .execute(&pools.clinical)
        .await
        .expect("a fence of the history the restore lost");
    }
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(member)
        .execute(&pools.party)
        .await
        .expect("a change after the restore, at revision 1");
    svc.raise_fences().await.expect("the copy");
    let (revision, epoch): (i64, i64) =
        sqlx::query_as("SELECT revision, epoch FROM access_fence WHERE key = $1")
            .bind(state.key.digest(member))
            .fetch_one(&pools.clinical)
            .await
            .expect("the member's fence");
    assert_eq!(
        (revision, epoch),
        (1, state.epoch),
        "the store's epoch's fence replaced the lost epoch's higher revision"
    );
    let snapshot: String = sqlx::query_scalar("SELECT pg_current_snapshot()::text")
        .fetch_one(&pools.party)
        .await
        .expect("a party snapshot");
    let held = ferroehr::storage::version_repo::fence::FenceHeld {
        snapshot: Arc::new(snapshot.parse().expect("a snapshot")),
        keys: vec![state.key.digest(other)],
        epoch: state.epoch,
    };
    let mut conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    assert!(
        ferroehr::storage::version_repo::fence::check(&mut conn, &held)
            .await
            .expect("the check"),
        "a lost epoch's fence of another party never refuses"
    );
}

/// An ordinary restart, a second boot over the same store, raises no
/// sentinel, so it refuses no decision in flight; a boot that finds the
/// epoch moved, as after a restore, raises it once.
#[tokio::test]
async fn only_a_moved_epoch_raises_the_sentinel_at_boot() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let sentinel = || async {
        sqlx::query_scalar::<_, i64>("SELECT revision FROM access_fence_party WHERE party_id = $1")
            .bind(SENTINEL)
            .fetch_one(&pools.party)
            .await
            .expect("the sentinel's fence")
    };
    FerroEhrService::new(&pools)
        .prepare_fences()
        .await
        .expect("the first boot");
    let booted = sentinel().await;
    FerroEhrService::new(&pools)
        .prepare_fences()
        .await
        .expect("a restart");
    assert_eq!(sentinel().await, booted, "a restart raises no sentinel");
    sqlx::query("UPDATE party.access_fence_mode SET epoch = epoch + 1")
        .execute(&pool)
        .await
        .expect("a store whose epoch the boot will find moved");
    FerroEhrService::new(&pools)
        .prepare_fences()
        .await
        .expect("a boot after a restore");
    assert_eq!(
        sentinel().await,
        booted + 1,
        "a boot that finds the epoch moved raises the sentinel"
    );
}

/// A clinical statement that waited on a lock across the fence's commit
/// before it wrote takes its transaction id after the answer's first look,
/// and its transaction holds no snapshot between its statements. The answer still waits
/// for that transaction, and the fence check its last statement makes
/// before its commit refuses it.
#[tokio::test]
async fn a_write_blocked_across_the_fence_is_waited_for_and_refused() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let svc = Arc::new(FerroEhrService::new(&pools));
    svc.prepare_fences().await.expect("the fences prepare");
    let state = svc.grants().load_fence().await.expect("the key");
    let member = Uuid::now_v7();
    let decided: String = sqlx::query_scalar("SELECT pg_current_snapshot()::text")
        .fetch_one(&pools.party)
        .await
        .expect("the decision's snapshot, before the fence");
    sqlx::query(
        "INSERT INTO access_fence (key, revision, xact, epoch, epoch_order) \
         VALUES ($1, 1, '1', 0, 0)",
    )
    .bind(vec![9_u8; 16])
    .execute(&pools.clinical)
    .await
    .expect("a row the write and a holder both lock");
    let mut holder_conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    let mut holder = sqlx::Connection::begin(&mut *holder_conn)
        .await
        .expect("the lock holder");
    sqlx::query("SELECT pg_advisory_xact_lock(6851)")
        .execute(&mut *holder)
        .await
        .expect("the lock the write waits on before it writes");
    let (wrote_tx, wrote_rx) = tokio::sync::oneshot::channel::<()>();
    let (commit_tx, commit_rx) = tokio::sync::oneshot::channel::<()>();
    let writer = tokio::spawn({
        let (clinical, svc, state) = (pools.clinical.clone(), Arc::clone(&svc), Arc::clone(&state));
        async move {
            let mut conn = ferroehr::db::acquire::acquire(&clinical)
                .await
                .expect("a connection");
            let mut tx = sqlx::Connection::begin(&mut *conn)
                .await
                .expect("the write's transaction");
            sqlx::query(
                "WITH waited AS (SELECT pg_advisory_xact_lock(6851)) \
                 UPDATE access_fence SET revision = revision FROM waited WHERE key = $1",
            )
            .bind(vec![9_u8; 16])
            .execute(&mut *tx)
            .await
            .expect("its write, which takes its transaction id once past the lock");
            wrote_tx.send(()).expect("the test waits");
            commit_rx.await.expect("the test lets it go on");
            let held = ferroehr::storage::version_repo::fence::FenceHeld {
                snapshot: Arc::new(decided.parse().expect("a snapshot")),
                keys: vec![state.key.digest(member)],
                epoch: state.epoch,
            };
            let holds = ferroehr::storage::version_repo::fence::check(&mut tx, &held)
                .await
                .expect("its last statement checks the fences");
            drop(svc);
            tx.rollback().await.expect("refused, it commits nothing");
            holds
        }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(member)
        .execute(&pools.party)
        .await
        .expect("the withdrawal commits its fence while the write waits");
    let answering = tokio::spawn({
        let svc = Arc::clone(&svc);
        async move { svc.answer_fences().await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    holder.commit().await.expect("the lock goes");
    wrote_rx.await.expect("the write took its transaction id");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !answering.is_finished(),
        "the answer waits for the written transaction between its statements"
    );
    commit_tx.send(()).expect("the writer waits");
    assert!(
        !writer.await.expect("the writer"),
        "the fence check before its commit refuses the write"
    );
    answering
        .await
        .expect("the answer task")
        .expect("then the withdrawal answers");
}

/// A second preparation of the schema, as every boot under
/// `migrations = "apply"` runs it, draws no key and raises no sentinel.
#[tokio::test]
async fn a_second_schema_preparation_raises_no_sentinel() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let sentinel = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT revision FROM party.access_fence_party WHERE party_id = $1",
        )
        .bind(SENTINEL)
        .fetch_optional(&pool)
        .await
        .expect("the sentinel's fence, if one was raised")
    };
    let settings = ferroehr::db::DbConfig::new(db.url());
    ferroehr::db::apply_schema(&settings)
        .await
        .expect("a boot's preparation");
    let prepared = sentinel().await;
    ferroehr::db::apply_schema(&settings)
        .await
        .expect("the next boot's preparation");
    assert_eq!(
        sentinel().await,
        prepared,
        "a second preparation raises no sentinel"
    );
}

/// A service whose own copy finds the store's epoch moved forgets the key
/// and epoch it held, so its next write reads them again and is not refused
/// under the old epoch.
#[tokio::test]
async fn a_service_that_moves_the_epoch_forgets_its_own_key() {
    let clinical_db = testkit::db().await.expect("testkit database");
    let party_db = testkit::db().await.expect("testkit database");
    let pools = DomainPools {
        clinical: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Clinical),
        party: ferroehr::db::domain_pool_from(&party_db.pool(), Domain::Party),
        audit: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Audit),
    };
    let svc = FerroEhrService::new(&pools);
    svc.prepare_fences().await.expect("the fences prepare");
    sqlx::query("UPDATE party.access_fence_mode SET epoch = epoch + 1")
        .execute(&party_db.pool())
        .await
        .expect("an epoch the store no longer has, as a promotion leaves it");
    svc.grants().forget_fence();
    let stale = svc.grants().load_fence().await.expect("the key");
    svc.raise_fences()
        .await
        .expect("the copy catches the store's epoch");
    assert!(
        svc.grants().fence_state().is_none(),
        "the service that moved the epoch forgets the key it held"
    );
    let fresh = svc.grants().load_fence().await.expect("the key again");
    assert_ne!(fresh.epoch, stale.epoch, "the key is read in the new epoch");
}

/// A promotion or restore under running replicas moves the epoch, which
/// the next copy catches: it raises the sentinel in the new epoch, so a
/// decision checked under the old one is refused, and a refusal under the
/// old epoch drops the replica's key while a party's refusal keeps it.
#[tokio::test]
async fn a_moved_epoch_is_caught_by_the_next_copy() {
    let clinical_db = testkit::db().await.expect("testkit database");
    let party_db = testkit::db().await.expect("testkit database");
    let pools = DomainPools {
        clinical: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Clinical),
        party: ferroehr::db::domain_pool_from(&party_db.pool(), Domain::Party),
        audit: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Audit),
    };
    let svc = FerroEhrService::new(&pools);
    svc.prepare_fences().await.expect("the fences prepare");
    let old = svc.grants().load_fence().await.expect("the key");
    let member = Uuid::now_v7();
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(member)
        .execute(&pools.party)
        .await
        .expect("a change");
    svc.raise_fences().await.expect("the copy");
    let before: String = sqlx::query_scalar("SELECT '1:1:'::text")
        .fetch_one(&pools.party)
        .await
        .expect("a snapshot before the change");
    let mut conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    let held = ferroehr::storage::version_repo::fence::FenceHeld {
        snapshot: Arc::new(before.parse().expect("a snapshot")),
        keys: vec![old.key.digest(member)],
        epoch: old.epoch,
    };
    assert!(
        !ferroehr::storage::version_repo::fence::check(&mut conn, &held)
            .await
            .expect("the check"),
        "the party's fence refuses"
    );
    svc.forget_fence_if_rekeyed(&mut conn).await;
    assert!(
        svc.grants().fence_state().is_some(),
        "a party's refusal keeps the key"
    );
    sqlx::query("UPDATE party.access_fence_mode SET epoch = epoch + 1")
        .execute(&party_db.pool())
        .await
        .expect("an epoch the store no longer has, as a promotion leaves it");
    sqlx::query("UPDATE access_fence SET epoch = epoch + 1")
        .execute(&pools.clinical)
        .await
        .expect("the clinical fences raised in that epoch");
    let replica = FerroEhrService::new(&pools);
    let stale = replica
        .grants()
        .load_fence()
        .await
        .expect("the replica's key");
    svc.raise_fences()
        .await
        .expect("the next copy catches the store's epoch");
    let after: String = sqlx::query_scalar("SELECT pg_current_snapshot()::text")
        .fetch_one(&pools.party)
        .await
        .expect("a snapshot after the copy");
    let held = ferroehr::storage::version_repo::fence::FenceHeld {
        snapshot: Arc::new(after.parse().expect("a snapshot")),
        keys: Vec::new(),
        epoch: stale.epoch,
    };
    assert!(
        !ferroehr::storage::version_repo::fence::check(&mut conn, &held)
            .await
            .expect("the check"),
        "the copy raised the sentinel in the store's epoch, refusing the old one"
    );
    replica.forget_fence_if_rekeyed(&mut conn).await;
    assert!(
        replica.grants().fence_state().is_none(),
        "a refusal under another epoch drops the replica's key"
    );
}

/// A party change whose door raise read the old epoch commits before a move
/// of the epoch does, so a decision whose snapshot misses the change is
/// refused by the moved sentinel rather than passing the change's fence of
/// the old epoch.
#[tokio::test]
async fn a_door_raise_racing_an_epoch_move_commits_before_it() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let svc = Arc::new(FerroEhrService::new(&pools));
    svc.prepare_fences().await.expect("the fences prepare");
    sqlx::query("UPDATE party.access_fence_mode SET epoch = epoch + 1")
        .execute(&pool)
        .await
        .expect("an epoch the store no longer has");
    let member = Uuid::now_v7();
    let mut change_conn = ferroehr::db::acquire::acquire(&pools.party)
        .await
        .expect("a connection");
    let mut change = sqlx::Connection::begin(&mut *change_conn)
        .await
        .expect("a withdrawal");
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(member)
        .execute(&mut *change)
        .await
        .expect("its fence, raised through the door in the old epoch");
    let moving = tokio::spawn({
        let svc = Arc::clone(&svc);
        async move { svc.raise_fences().await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let decided: String = sqlx::query_scalar("SELECT pg_current_snapshot()::text")
        .fetch_one(&pools.party)
        .await
        .expect("a decision's snapshot, which misses the withdrawal");
    assert!(
        !moving.is_finished(),
        "the move waits for the change that raised a fence"
    );
    change.commit().await.expect("the withdrawal commits");
    moving
        .await
        .expect("the move task")
        .expect("then the epoch moves");
    let state = svc.grants().load_fence().await.expect("the key");
    let mut conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    let held = ferroehr::storage::version_repo::fence::FenceHeld {
        snapshot: Arc::new(decided.parse().expect("a snapshot")),
        keys: vec![state.key.digest(member)],
        epoch: state.epoch,
    };
    assert!(
        !ferroehr::storage::version_repo::fence::check(&mut conn, &held)
            .await
            .expect("the check"),
        "a decision that missed the withdrawal is refused in the new epoch"
    );
}

/// A copy that read its fences before another replica moved the epoch never
/// puts the sentinel back in the old epoch, which would refuse every write.
#[tokio::test]
async fn a_copy_racing_an_epoch_move_keeps_the_later_epoch() {
    let clinical_db = testkit::db().await.expect("testkit database");
    let party_db = testkit::db().await.expect("testkit database");
    let pools = DomainPools {
        clinical: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Clinical),
        party: ferroehr::db::domain_pool_from(&party_db.pool(), Domain::Party),
        audit: ferroehr::db::domain_pool_from(&clinical_db.pool(), Domain::Audit),
    };
    let other = Arc::new(FerroEhrService::new(&pools));
    let armed = Arc::new(AtomicBool::new(false));
    let svc = FerroEhrService::new(&pools).with_before_fence_copy_seam({
        let (party, other, armed) = (party_db.pool(), Arc::clone(&other), Arc::clone(&armed));
        move || {
            let (party, other, armed) = (party.clone(), Arc::clone(&other), Arc::clone(&armed));
            async move {
                if armed.swap(false, Ordering::AcqRel) {
                    sqlx::query(
                        "INSERT INTO party.access_fence_key (generation, key, inner_pad, outer_pad) \
                         SELECT generation + 1, key, inner_pad, outer_pad \
                         FROM party.access_fence_key ORDER BY generation DESC LIMIT 1",
                    )
                    .execute(&party)
                    .await
                    .expect("a new key generation moves the epoch");
                    other
                        .raise_fences()
                        .await
                        .expect("another replica copies the moved sentinel");
                }
            }
        }
    });
    svc.prepare_fences().await.expect("the fences prepare");
    sqlx::query("SELECT party.access_fence_raise(ARRAY[$1]::uuid[])")
        .bind(SENTINEL)
        .execute(&party_db.pool())
        .await
        .expect("a sentinel left to copy in the old epoch");
    armed.store(true, Ordering::Release);
    svc.raise_fences().await.expect("the copy");
    assert!(
        !armed.load(Ordering::Acquire),
        "the epoch moved between the copy's read and its write"
    );
    let moved: (i64, i64) =
        sqlx::query_as("SELECT epoch, epoch_order FROM party.access_fence_mode")
            .fetch_one(&party_db.pool())
            .await
            .expect("the store's epoch");
    let sentinel: (i64, i64) = sqlx::query_as(
        "SELECT epoch, epoch_order FROM access_fence \
         WHERE key = '\\x00000000000000000000000000000000'::bytea",
    )
    .fetch_one(&pools.clinical)
    .await
    .expect("the clinical sentinel");
    assert_eq!(
        sentinel, moved,
        "the stale copy leaves the sentinel in the later epoch"
    );
}

/// A clinical session that turned activity tracking off shows no transaction
/// start, and the answer still waits for its transaction.
#[tokio::test]
async fn a_session_without_activity_tracking_is_waited_for() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let svc = Arc::new(FerroEhrService::new(&pools));
    svc.prepare_fences().await.expect("the fences prepare");
    let mut untracked_conn = ferroehr::db::acquire::acquire(&pools.clinical)
        .await
        .expect("a connection");
    sqlx::query("SET track_activities = off")
        .execute(&mut *untracked_conn)
        .await
        .expect("a session that reports no activity");
    let mut untracked = sqlx::Connection::begin(&mut *untracked_conn)
        .await
        .expect("a commit in flight");
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *untracked)
        .await
        .expect("its snapshot held to its end");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *untracked)
        .await
        .expect("its process, and its snapshot, taken before the fence");
    sqlx::query("SELECT pg_current_xact_id()")
        .execute(&mut *untracked)
        .await
        .expect("it writes");
    let started: Option<String> =
        sqlx::query_scalar("SELECT xact_start::text FROM pg_stat_activity WHERE pid = $1")
            .bind(pid)
            .fetch_one(&pools.clinical)
            .await
            .expect("its activity row");
    assert_eq!(started, None, "it shows no transaction start");
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(Uuid::now_v7())
        .execute(&pools.party)
        .await
        .expect("the withdrawal commits its fence");
    let answering = tokio::spawn({
        let svc = Arc::clone(&svc);
        async move { svc.answer_fences().await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !answering.is_finished(),
        "the withdrawal does not answer while the untracked commit is in flight"
    );
    untracked.commit().await.expect("the commit lands");
    answering
        .await
        .expect("the answer task")
        .expect("then the withdrawal answers");
    sqlx::query("RESET track_activities")
        .execute(&mut *untracked_conn)
        .await
        .expect("tracking back on");
}

/// A forget that comes while the fence key and epoch are read is not undone
/// by keeping what was read: the key kept is read after it.
#[tokio::test]
async fn a_forget_during_a_fence_read_is_not_overwritten() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let armed = Arc::new(AtomicBool::new(false));
    let service: Arc<std::sync::OnceLock<Arc<FerroEhrService>>> = Arc::default();
    let svc = Arc::new(FerroEhrService::new(&pools).with_after_fence_read_seam({
        let (pool, armed, service) = (pool.clone(), Arc::clone(&armed), Arc::clone(&service));
        move || {
            let (pool, armed, service) = (pool.clone(), Arc::clone(&armed), Arc::clone(&service));
            async move {
                if armed.swap(false, Ordering::AcqRel) {
                    sqlx::query("UPDATE party.access_fence_mode SET epoch = epoch + 1")
                        .execute(&pool)
                        .await
                        .expect("the epoch moves while the key is read");
                    service.get().expect("the service").grants().forget_fence();
                }
            }
        }
    }));
    service.set(Arc::clone(&svc)).expect("set once");
    svc.prepare_fences().await.expect("the fences prepare");
    svc.grants().forget_fence();
    armed.store(true, Ordering::Release);
    svc.grants().load_fence().await.expect("the key");
    assert!(
        !armed.load(Ordering::Acquire),
        "the forget came during the read"
    );
    let stored: i64 = sqlx::query_scalar("SELECT epoch FROM party.access_fence_mode")
        .fetch_one(&pool)
        .await
        .expect("the store's epoch");
    assert_eq!(
        svc.grants().fence_state().map(|state| state.epoch),
        Some(stored),
        "the key kept is the one read after the forget"
    );
}

/// A move orders its epoch above the clinical sentinel's, whatever the party
/// store's clock says, and refuses to move without that floor.
#[tokio::test]
async fn a_move_orders_its_epoch_above_the_clinical_sentinel() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let svc = FerroEhrService::new(&pools);
    svc.prepare_fences().await.expect("the fences prepare");
    let ahead = 1_i64 << 62;
    sqlx::query(
        "UPDATE access_fence SET epoch_order = $1 \
         WHERE key = '\\x00000000000000000000000000000000'::bytea",
    )
    .bind(ahead)
    .execute(&pools.clinical)
    .await
    .expect("a sentinel ordered by a clock far ahead of this store's");
    sqlx::query("UPDATE party.access_fence_mode SET epoch = epoch + 1")
        .execute(&pool)
        .await
        .expect("an epoch the store no longer has");
    svc.raise_fences().await.expect("the round moves the epoch");
    let moved: (i64, i64) =
        sqlx::query_as("SELECT epoch, epoch_order FROM party.access_fence_mode")
            .fetch_one(&pool)
            .await
            .expect("the store's epoch");
    assert!(
        moved.1 > ahead,
        "the move orders above the clinical sentinel"
    );
    let sentinel: (i64, i64) = sqlx::query_as(
        "SELECT epoch, epoch_order FROM access_fence \
         WHERE key = '\\x00000000000000000000000000000000'::bytea",
    )
    .fetch_one(&pools.clinical)
    .await
    .expect("the clinical sentinel");
    assert_eq!(
        sentinel, moved,
        "the moved sentinel replaced the clinical one"
    );
    sqlx::query("UPDATE party.access_fence_mode SET epoch = epoch + 1")
        .execute(&pool)
        .await
        .expect("the epoch moves again");
    let refused = sqlx::query("SELECT party.access_fence_refresh_epoch(NULL)")
        .execute(&pools.party)
        .await
        .expect_err("a move without a floor is refused");
    assert!(
        refused.to_string().contains("no clinical floor"),
        "it says why: {refused}"
    );
}

/// A boot that sets the mode while a move holds the fence table lock waits
/// for it, and the move can still write the mode row: the boot takes the
/// table lock before the row, as a move does, so neither deadlocks.
#[tokio::test]
async fn a_boot_racing_a_move_does_not_deadlock() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let svc = Arc::new(FerroEhrService::new(&pools));
    svc.prepare_fences().await.expect("the fences prepare");
    sqlx::query("UPDATE party.access_fence_mode SET epoch = epoch + 1")
        .execute(&pool)
        .await
        .expect("an epoch the store no longer has");
    let mut moving_conn = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("a connection");
    let mut moving = sqlx::Connection::begin(&mut *moving_conn)
        .await
        .expect("a move");
    sqlx::query("LOCK TABLE party.access_fence_party IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *moving)
        .await
        .expect("the move's table lock");
    let booting = tokio::spawn({
        let svc = Arc::clone(&svc);
        async move { svc.prepare_fences().await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    sqlx::query("UPDATE party.access_fence_mode SET epoch_order = epoch_order WHERE singleton")
        .execute(&mut *moving)
        .await
        .expect("the move writes the mode row while the boot waits");
    moving.commit().await.expect("the move commits");
    booting
        .await
        .expect("the boot task")
        .expect("then the boot sets the mode");
}

/// A move waits for the fence table lock at most its `lock_timeout`, so party
/// writes queued behind it do not stall, and the next round moves.
#[tokio::test]
async fn a_move_waits_at_most_its_lock_timeout() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let pools = DomainPools::from_shared(&pool);
    let svc = FerroEhrService::new(&pools);
    svc.prepare_fences().await.expect("the fences prepare");
    sqlx::query("UPDATE party.access_fence_mode SET epoch = epoch + 1")
        .execute(&pool)
        .await
        .expect("an epoch the store no longer has");
    let mut holder_conn = ferroehr::db::acquire::acquire(&pools.party)
        .await
        .expect("a connection");
    let mut holder = sqlx::Connection::begin(&mut *holder_conn)
        .await
        .expect("a long party write");
    sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
        .bind(Uuid::now_v7())
        .bind(Uuid::now_v7())
        .execute(&mut *holder)
        .await
        .expect("its fence, holding the fence table");
    let waited = tokio::time::timeout(Duration::from_secs(5), svc.raise_fences())
        .await
        .expect("the move gives up within its lock timeout");
    assert!(waited.is_err(), "the round fails, and the epoch stays");
    holder.commit().await.expect("the party write commits");
    svc.raise_fences().await.expect("the next round moves");
    let moved: bool = sqlx::query_scalar("SELECT party.access_fence_epoch_moved()")
        .fetch_one(&pool)
        .await
        .expect("the epoch");
    assert!(!moved, "the epoch moved");
}

/// The memberships that each statement of the per-row work test (#7171)
/// writes for its party `$1`: `$2` rows, all of the team `$3`.
const MEMBERSHIPS: &str = "INSERT INTO binding_caller_fact \
     (holder_id, ordinal, kind, party_id, target_id, lifecycle_state, role_validity, validity) \
     SELECT $1, g, 'member_of', $1, $3, '532', '(,)', '(,)' FROM generate_series(1, $2) g";

/// What the running transaction did to `access_fence_party` so far: the row
/// versions it wrote, and the blocks of the table and its indexes it read.
///
/// The counters still hold what the session has not reported of its earlier
/// transactions, so a caller takes the difference of two readings.
const FENCE_WORK: &str = "SELECT \
     pg_stat_get_xact_tuples_inserted(f.oid) + pg_stat_get_xact_tuples_updated(f.oid), \
     pg_stat_get_xact_blocks_fetched(f.oid) + (SELECT sum(pg_stat_get_xact_blocks_fetched(i.indexrelid))::bigint \
                                               FROM pg_index i WHERE i.indrelid = f.oid) \
     FROM (VALUES ('party.access_fence_party'::regclass)) f (oid)";

/// The row versions and the blocks of `access_fence_party` that one
/// statement of `rows` memberships of a new party costs, rolled back.
async fn fence_work(party: &PgPool, rows: i32) -> (i64, i64) {
    let mut conn = ferroehr::db::acquire::acquire(party)
        .await
        .expect("a connection");
    let mut tx = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("a transaction");
    let before: (i64, i64) = sqlx::query_as(FENCE_WORK)
        .fetch_one(&mut *tx)
        .await
        .expect("the counters before the statement");
    sqlx::query(MEMBERSHIPS)
        .bind(Uuid::now_v7())
        .bind(rows)
        .bind(Uuid::now_v7())
        .execute(&mut *tx)
        .await
        .expect("the memberships are written");
    let after: (i64, i64) = sqlx::query_as(FENCE_WORK)
        .fetch_one(&mut *tx)
        .await
        .expect("the counters after the statement");
    tx.rollback().await.expect("rolled back");
    (after.0 - before.0, after.1 - before.1)
}

/// A statement that writes many memberships of one party raises the fence of
/// that party and of the team once each, and reads no more of the fence for
/// each row when it writes sixteen times as many (#7171). Both are counted by
/// the database (#8764).
#[tokio::test]
async fn a_statement_of_many_rows_of_one_party_raises_its_fence_once() {
    let db = testkit::db().await.expect("testkit database");
    let (party, _svc) = shared(&db.pool());
    let holder = Uuid::now_v7();
    sqlx::query(MEMBERSHIPS)
        .bind(holder)
        .bind(64_i32)
        .bind(Uuid::now_v7())
        .execute(&party)
        .await
        .expect("the memberships are written");
    let revision: i64 =
        sqlx::query_scalar("SELECT revision FROM access_fence_party WHERE party_id = $1")
            .bind(holder)
            .fetch_one(&party)
            .await
            .expect("the party's fence");
    assert_eq!(revision, 1, "one statement raises the party's fence once");
    let (small_versions, small_blocks) = fence_work(&party, 2048).await;
    assert_eq!(small_versions, 2, "fence row versions for 2048 rows");
    assert!(small_blocks > 0, "the blocks of the fence are counted");
    let (large_versions, large_blocks) = fence_work(&party, 32768).await;
    assert_eq!(large_versions, 2, "fence row versions for 32768 rows");
    assert!(
        2 * large_blocks <= 3 * 16 * small_blocks,
        "a row reads at most 1.5 times the blocks of the fence: {large_blocks} for 32768 rows \
         against {small_blocks} for 2048"
    );
}
