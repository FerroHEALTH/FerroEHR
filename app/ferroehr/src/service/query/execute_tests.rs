// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

use super::{AqlError, ExecError, map_exec_error};
use crate::error::ServiceError;
use crate::error::refusal::Malformed;

/// Whether `error` is the overload the wire answers `503` (plus
/// `Retry-After`).
fn sheds(error: &ServiceError) -> bool {
    matches!(error, ServiceError::Overloaded(_))
}

/// The query path's database leg is classified, not blanket-500: a
/// pool-acquire timeout sheds as `service_overloaded` (→ 503 +
/// `Retry-After`) exactly as every other database leg does, while a
/// genuine driver fault stays an `exception` (→ 500) with the curated
/// message.
#[test]
fn query_database_failures_are_classified() {
    let shed = map_exec_error(AqlError::Exec(ExecError::Database(
        sqlx::Error::PoolTimedOut,
    )));
    assert!(
        sheds(&shed),
        "a pool-acquire timeout on the query path sheds"
    );

    let fault = map_exec_error(AqlError::Exec(ExecError::Database(
        sqlx::Error::RowNotFound,
    )));
    match fault {
        ServiceError::Fault(curated) => assert!(
            !curated.message.contains("RowNotFound"),
            "the driver diagnostic never reaches the wire body, got {}",
            curated.message
        ),
        other => {
            panic!("an unclassified driver failure is still a server fault, got {other:?}")
        }
    }
}

/// A cast the database refuses is the query's fault (`400`), and its
/// message never claims the value came from a query parameter: a literal
/// written in the query reaches the same cast (#4378).
#[test]
fn a_cast_refusal_names_no_query_parameter() {
    for sqlstate in ["22007", "22008", "22P02"] {
        let err = map_exec_error(AqlError::Exec(ExecError::Database(
            crate::storage::error::tests::db_error(sqlstate),
        )));
        let ServiceError::BadRequest(refusal) = err else {
            panic!("{sqlstate}: a cast refusal is a precondition, got {err:?}");
        };
        assert_eq!(refusal.kind, Malformed::Precondition, "{sqlstate}");
        assert!(
            !refusal.message.contains("parameter"),
            "{sqlstate}: {}",
            refusal.message
        );
    }
}

/// A statement PostgreSQL refuses for its own complexity limit is the
/// query's fault (`400`), not the server's.
#[test]
fn a_program_limit_refusal_is_a_precondition() {
    for sqlstate in ["54000", "54001"] {
        let err = map_exec_error(AqlError::Exec(ExecError::Database(
            crate::storage::error::tests::db_error(sqlstate),
        )));
        assert!(
            matches!(&err, ServiceError::BadRequest(r) if r.kind == Malformed::Precondition),
            "{sqlstate}: got {err:?}"
        );
    }
}

/// An overrun of the execution budget is the timeout refusal, and its
/// message names the budget.
#[test]
fn an_overrun_budget_is_a_timeout_naming_it() {
    let failure = super::Failure::timeout(std::time::Duration::from_millis(250));
    assert!(
        matches!(&*failure.error, ServiceError::Timeout(r) if r.message.contains("250ms")),
        "got {:?}",
        failure.error
    );
}

/// A closed pool: every acquire on it fails before any statement runs.
async fn closed_pool() -> sqlx::PgPool {
    let options = sqlx::postgres::PgConnectOptions::new()
        .host("ferroehr-acquire-test.invalid")
        .username("nobody")
        .database("nothing");
    let pool = sqlx::postgres::PgPoolOptions::new().connect_lazy_with(options);
    pool.close().await;
    pool
}

/// An AQL execution that cannot obtain a connection fails in the acquire
/// phase and answers `service_overloaded` (→ `503` plus `Retry-After`): no
/// statement ran, so the request can be repeated.
#[tokio::test]
async fn an_acquire_failure_on_execution_answers_503() {
    let ast = super::parse_str("SELECT e/ehr_id/value FROM EHR e").expect("the query parses");
    let params = crate::aql::ir::Params::default();
    let profile = crate::config::profile::SpecProfile::default();
    let ir = crate::aql::plan(&ast, &params, profile).expect("the query plans");
    let ctx = crate::aql::sql::SqlCtx {
        care_relationships: crate::aql::sql::readers::CareRelationships::default(),
        composition_reads: crate::aql::sql::composition_reads::CompositionReads::Every,
        system_id: "sys.example.com".to_owned(),
        ehr_ids: Vec::new(),
        ehr_scope_kind: crate::aql::sql::EhrScopeKind::Named,
        ehr_access: crate::access_eval::condition::AccessCondition::default(),
        limit: None,
        offset: None,
        archetype_lineage: std::sync::Arc::new(crate::aql::lineage::ArchetypeLineage::default()),
        policy_parties: crate::aql::sql::readers::PolicyParties::Served,
        access_settings: crate::aql::sql::readers::EhrAccessReaders::Every,
        own_records: None,
        caseload: None,
    };
    let pool = closed_pool().await;
    let failure = crate::aql::exec::execute(&pool, &ir, None, &params, &ctx, profile)
        .await
        .expect_err("a closed pool yields no connection");
    assert!(
        matches!(failure, AqlError::Exec(ExecError::Acquire(_))),
        "the failure carries the acquire phase, got {failure:?}"
    );
    assert!(sheds(&map_exec_error(failure)));
}

/// A node-codec read that cannot obtain a connection answers `503` too.
#[tokio::test]
async fn an_acquire_failure_while_assembling_answers_503() {
    let failure = crate::db::acquire::acquire(&closed_pool().await)
        .await
        .expect_err("a closed pool yields no connection");
    let err = map_exec_error(AqlError::Exec(ExecError::Assembly(
        crate::storage::error::StorageError::Acquire(failure),
    )));
    assert!(sheds(&err));
}
