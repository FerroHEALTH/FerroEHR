// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fences (#6851, #6854): which change of the binding side table
//! raises whose fence, the revision a transaction takes at its commit, the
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

/// The parties the committed transactions noted and nobody copied, sorted,
/// with the revision each took.
async fn pending(party: &PgPool) -> Vec<(Uuid, i64)> {
    sqlx::query_as(
        "SELECT party_id, revision FROM access_fence_pending \
         WHERE revision IS NOT NULL ORDER BY party_id, revision",
    )
    .fetch_all(party)
    .await
    .expect("the pending fences")
}

/// The parties `sql`, run in one transaction on `party`, notes; the pending
/// rows are cleared first and after.
async fn noted(party: &PgPool, sql: &[String]) -> Vec<Uuid> {
    sqlx::query("DELETE FROM access_fence_pending")
        .execute(party)
        .await
        .expect("cleared");
    let mut tx = party.begin().await.expect("a transaction");
    for statement in sql {
        sqlx::query(sqlx::AssertSqlSafe(statement.clone()))
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    tx.commit().await.expect("committed");
    let mut parties: Vec<Uuid> = pending(party).await.into_iter().map(|(p, _)| p).collect();
    parties.dedup();
    sqlx::query("DELETE FROM access_fence_pending")
        .execute(party)
        .await
        .expect("cleared");
    parties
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
            "a caller facts stamp: its party",
            vec![format!(
                "INSERT INTO binding_caller_fact_party (party_id, stamped_xid) \
                 VALUES ('{a}', pg_current_xact_id())"
            )],
            vec![a],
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

/// A transaction takes one fence revision at its commit, above every one
/// committed before it, and a transaction that changed no binding row takes
/// none.
#[tokio::test]
async fn a_transaction_takes_one_fence_revision_at_its_commit() {
    let db = testkit::db().await.expect("testkit database");
    let (party, _svc) = shared(&db.pool());
    let revision = || async {
        sqlx::query_scalar::<_, i64>("SELECT fence_revision FROM binding_grant_revision")
            .fetch_one(&party)
            .await
            .expect("the fence revision")
    };
    let before = revision().await;
    let mut tx = party.begin().await.expect("a transaction");
    for member in [Uuid::now_v7(), Uuid::now_v7()] {
        sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
            .bind(Uuid::now_v7())
            .bind(member)
            .execute(&mut *tx)
            .await
            .expect("a membership");
    }
    assert_eq!(revision().await, before, "nothing moves before the commit");
    tx.commit().await.expect("committed");
    assert_eq!(revision().await, before + 1, "one revision per transaction");
    let revisions: Vec<i64> = pending(&party).await.into_iter().map(|(_, r)| r).collect();
    assert!(
        revisions.iter().all(|r| *r == before + 1),
        "every noted party takes the transaction's revision: {revisions:?}"
    );
    sqlx::query("SELECT 1 FROM binding_membership")
        .execute(&party)
        .await
        .expect("a read");
    assert_eq!(revision().await, before + 1, "a read takes none");
}

/// The digest the party store computes for a party is the HMAC-SHA256 the
/// service computes under the same key, truncated to 16 bytes, and the
/// sentinel's is 16 zero bytes.
#[tokio::test]
async fn the_store_and_the_service_compute_one_digest() {
    let db = testkit::db().await.expect("testkit database");
    let (party, svc) = shared(&db.pool());
    let key = svc.fence_key().await.expect("the key");
    for id in [Uuid::now_v7(), Uuid::new_v4(), Uuid::max()] {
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
/// stopped between the clinical write and the delete is copied again, and
/// no fence is ever lowered.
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
    let key = svc.fence_key().await.expect("the key");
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
    let left = pending(&pools.party).await;
    assert!(!left.is_empty(), "and its rows in the party store");

    stop.store(true, Ordering::Release);
    let stopped = tokio::spawn({
        let svc = Arc::clone(&svc);
        async move { svc.raise_fences().await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    stopped.abort();
    let raised = fence(member).await.expect("the copy raised the fence");
    assert_eq!(
        pending(&pools.party).await,
        left,
        "the copy stopped before its rows went"
    );

    stop.store(false, Ordering::Release);
    svc.raise_fences().await.expect("the reconciler runs");
    assert_eq!(fence(member).await, Some(raised), "copied again, unchanged");
    assert!(pending(&pools.party).await.is_empty(), "and the rows went");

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
    let mut in_flight = pools.clinical.begin().await.expect("a commit in flight");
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
    let mut stuck = pools
        .clinical
        .begin()
        .await
        .expect("a commit that does not end");
    sqlx::query("SELECT pg_current_xact_id()")
        .execute(&mut *stuck)
        .await
        .expect("it writes");
    let error = bounded.answer_fences().await.expect_err("the bound passes");
    assert!(
        matches!(error, ferroehr::error::ServiceError::Overloaded(_)),
        "a retryable 503: {error:?}"
    );
    stuck.rollback().await.expect("rolled back");
}

/// The party roles cannot write the mode row, nor change a key, except
/// through the function the service calls at boot.
#[tokio::test]
async fn only_the_boot_sets_the_mode() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let mut conn = pool.acquire().await.expect("a connection");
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
            error.as_database_error().and_then(|e| e.code()).as_deref(),
            Some("42501"),
            "{refused}: {error}"
        );
    }
    let door: bool =
        sqlx::query_scalar("SELECT party.access_fence_set_mode('elsewhere', 'elsewhere')")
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
            .bind(svc.fence_key().await.expect("the key").digest(member))
            .fetch_optional(&pools.clinical)
            .await
            .expect("the fence");
    let committed: i64 = sqlx::query_scalar("SELECT fence_revision FROM binding_grant_revision")
        .fetch_one(&pools.party)
        .await
        .expect("the fence revision");
    assert_eq!(raised, Some(committed), "raised at the commit's revision");
    assert!(
        pending(&pools.party).await.is_empty(),
        "nothing left to copy"
    );
}
