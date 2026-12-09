// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The EHR delete plans for the EHRs it deletes (#7178): its custom and
//! generic plans estimate the id set alike, as an array of a few ids. Read
//! by `generate_subscripts`, the set took the planner's default estimate of
//! a set-returning function, a thousand rows, and both plans hashed the
//! whole node table to delete one EHR's rows. No openEHR spec governs the
//! cascade or its SQL: our own design.

use serde::Deserialize;
use sqlx::Row as _;
use sqlx::types::Json;
use uuid::Uuid;

use crate::db::acquire::acquire;
use crate::db::domain::Domain;

/// The most rows either plan may expect of the id set: an array's estimate,
/// far below a set-returning function's default of a thousand.
const ARRAY_ESTIMATE: f64 = 10.0;

/// One statement of an `EXPLAIN (FORMAT JSON)` answer.
#[derive(Debug, Deserialize)]
struct Explained {
    /// The plan's root node.
    #[serde(rename = "Plan")]
    plan: PlanNode,
}

/// The fields of a plan node this test reads; the others are ignored.
#[derive(Debug, Deserialize)]
struct PlanNode {
    /// The node's kind, such as `Function Scan`.
    #[serde(rename = "Node Type")]
    node_type: String,
    /// The function a function scan reads.
    #[serde(rename = "Function Name")]
    function_name: Option<String>,
    /// The rows the planner expects of the node.
    #[serde(rename = "Plan Rows")]
    plan_rows: f64,
    /// The node's children.
    #[serde(rename = "Plans", default)]
    plans: Vec<PlanNode>,
}

/// The expected rows of every `unnest` function scan under `node`.
fn unnest_rows(node: &PlanNode, rows: &mut Vec<f64>) {
    if node.node_type == "Function Scan" && node.function_name.as_deref() == Some("unnest") {
        rows.push(node.plan_rows);
    }
    for child in &node.plans {
        unnest_rows(child, rows);
    }
}

/// The `unnest` estimates of an `EXPLAIN (FORMAT JSON)` answer.
fn estimates(explained: &[Explained]) -> Vec<f64> {
    let mut rows = Vec::new();
    for statement in explained {
        unnest_rows(&statement.plan, &mut rows);
    }
    rows
}

/// The generic plan and the custom plan of one id estimate the id set alike,
/// at an array's few rows, so the plan cache settles on the generic plan and
/// that plan reaches the deleted EHR's versions and nodes by their indexes.
#[tokio::test]
async fn the_delete_estimates_its_ids_as_an_array_in_both_plans() {
    let db = testkit::db().await.expect("testkit database");
    let pool = crate::db::domain_pool_from(&db.pool(), Domain::Clinical);
    let mut conn = acquire(&pool).await.expect("a connection");
    // A simple query: an extended-protocol bind would have to supply the
    // parameter the generic plan leaves open.
    let Json(generic): Json<Vec<Explained>> = sqlx::raw_sql(concat!(
        "EXPLAIN (GENERIC_PLAN, FORMAT JSON) ",
        delete_ehrs!()
    ))
    .fetch_one(&mut *conn)
    .await
    .expect("explain the generic plan")
    .try_get(0)
    .expect("EXPLAIN FORMAT JSON returns one json column");
    let Json(custom): Json<Vec<Explained>> =
        sqlx::query_scalar(concat!("EXPLAIN (FORMAT JSON) ", delete_ehrs!()))
            .bind(vec![Uuid::now_v7()])
            .bind(None::<&str>)
            .persistent(false)
            .fetch_one(&mut *conn)
            .await
            .expect("explain the custom plan of one id");
    let (generic, custom) = (estimates(&generic), estimates(&custom));
    assert!(
        !generic.is_empty(),
        "the generic plan reads the ids by unnest"
    );
    assert!(
        generic.len() == custom.len()
            && generic
                .iter()
                .zip(&custom)
                .all(|(g, c)| (g - c).abs() < 0.5),
        "both plans estimate the id set alike: {generic:?} and {custom:?}"
    );
    assert!(
        generic.iter().all(|rows| *rows <= ARRAY_ESTIMATE),
        "the id set is estimated as an array of a few ids: {generic:?}"
    );
}
