// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The two plans a statement of the AQL engine runs under: the one for its
//! values, and the generic one a connection may keep after five executions.
//!
//! An `EXPLAIN` that binds the values itself always plans for them, whatever
//! `plan_cache_mode` says, so the statement is prepared by name and executed
//! (`PostgreSQL` 19, "PREPARE", "Notes"). No openEHR spec governs access paths:
//! our own design.

use ferroehr::aql::sql::PreparedQuery;
use sea_query::QueryBuilder as _;
use serde_json::Value;
use sqlx::{Executor as _, PgConnection};

use crate::storage_plans::EXPLAIN;

/// The values of `plan_cache_mode` that choose each plan.
pub(crate) const MODES: [&str; 2] = ["force_custom_plan", "force_generic_plan"];

/// The type `PREPARE` declares for the bound `value`, the one sqlx sends for it.
fn sql_type(value: &sea_query::Value) -> &'static str {
    use sea_query::Value;
    match value {
        Value::Bool(_) => "boolean",
        Value::Int(_) => "integer",
        Value::BigInt(_) | Value::BigUnsigned(_) => "bigint",
        Value::Double(_) => "double precision",
        Value::Decimal(_) => "numeric",
        Value::Uuid(_) => "uuid",
        Value::String(_) => "text",
        Value::Array(sea_query::ArrayType::String, _) => "text[]",
        Value::Array(sea_query::ArrayType::Uuid, _) => "uuid[]",
        // The kind alone: a bound value is never printed.
        other => panic!("no type is known for {:?}", std::mem::discriminant(other)),
    }
}

/// The plan of `prepared`, run under `mode` on `conn`, whose transaction the
/// caller rolls back.
pub(crate) async fn explain_prepared(
    conn: &mut PgConnection,
    prepared: &PreparedQuery,
    mode: &str,
) -> Value {
    let bound = &prepared.values.0.0;
    let types: Vec<_> = bound.iter().map(sql_type).collect();
    let literals: Vec<_> = bound
        .iter()
        .map(|value| sea_query::PostgresQueryBuilder.value_to_string(value))
        .collect();
    // PostgreSQL refuses an empty list of either.
    let listed = |all: Vec<String>| {
        if all.is_empty() {
            String::new()
        } else {
            format!("({})", all.join(", "))
        }
    };
    let types = listed(types.into_iter().map(str::to_owned).collect());
    let literals = listed(literals);
    conn.execute(sqlx::AssertSqlSafe(format!(
        "SET LOCAL plan_cache_mode = {mode}"
    )))
    .await
    .expect("the plan mode");
    conn.execute(sqlx::AssertSqlSafe(format!(
        "PREPARE kept_plan {types} AS {}",
        prepared.sql
    )))
    .await
    .expect("prepare the statement");
    let plan = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}EXECUTE kept_plan {literals}"
    )))
    .persistent(false)
    .fetch_one(&mut *conn)
    .await
    .expect("explain the statement");
    // A prepared statement outlives the transaction it was made in.
    conn.execute("DEALLOCATE kept_plan")
        .await
        .expect("forget the statement");
    plan
}
