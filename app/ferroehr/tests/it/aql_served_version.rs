// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version an AQL row was served through is the one its served-version
//! locator names, and so the one the access record reads its facts from,
//! also after an update that leaves the content unchanged (#7630).
//!
//! Such an update stores its content once: the new version reads the node
//! rows of the version before it (#4415), whose `sys_version` is the earlier
//! version's. Regulation (EU) 2025/327 Annex II 3.2(c) and (e) asks the
//! record for the categories and the origin of the data accessed, which are
//! the served version's. No openEHR spec governs the locator: our own design.

use serde_json::Value;
use sqlx::PgPool;

use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::ids::EhrId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::query::request::AqlQueryRequest;

use crate::fixtures::{ckm_example, uv};
use crate::storage_plans::aql_sql_with;

/// The locator columns of the first served root.
const LOCATOR: [&str; 2] = ["access_vo_0", "access_sv_0"];

/// An EHR with one composition updated once with the same content: its
/// versions 1 and 2 share version 1's node rows.
async fn updated_unchanged(svc: &FerroEhrService, pool: &PgPool) -> (EhrId, uuid::Uuid) {
    let body = ckm_example(svc, "problem-list").await;
    let ehr = crate::fixtures::create_ehr(svc).await;
    let created = svc
        .create_composition(ehr, uv(&body, "249", None))
        .await
        .expect("commit the composition");
    let tip = created.version_uid();
    svc.update_composition(ehr, created.vo_id, uv(&body, "251", Some(&tip)))
        .await
        .expect("update it with the same content");
    let keys: Vec<(i32, i32)> = sqlx::query_as(
        "SELECT sys_version, content_key FROM clinical.version_hot WHERE vo_id = $1 ORDER BY 1",
    )
    .bind(created.vo_id.0)
    .fetch_all(pool)
    .await
    .expect("read the versions");
    assert_eq!(keys, [(1, 1), (2, 1)], "the update shares the content");
    (ehr, created.vo_id.0)
}

/// The `(vo_id, sys_version)` each row of `aql` over `ehr` names in its
/// locator, with the version uid its first column serves.
async fn served(pool: &PgPool, aql: &str, ehr: EhrId) -> Vec<(String, String)> {
    let params = Params::default().with("ehr", ParamValue::Str(ehr.0.to_string()));
    let prepared = aql_sql_with(aql, &params, Vec::new(), Some(10));
    let rows: Vec<Value> = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("SELECT to_jsonb(t) FROM ({}) t", prepared.sql)),
        prepared.values,
    )
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| panic!("{aql}: {e}"));
    rows.iter()
        .map(|row| {
            let [vo, sv] = LOCATOR.map(|column| row[column].to_string());
            (format!("{}::{sv}", vo.trim_matches('"')), row.to_string())
        })
        .collect()
}

/// After a content-unchanged update, every AQL shape's locator names the
/// version each row served: the trunk head, or each version under
/// `ALL_VERSIONS`.
#[tokio::test]
async fn the_locator_names_the_version_a_row_served_after_an_unchanged_update() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let (ehr, vo) = updated_unchanged(&svc, &pool).await;
    let head = format!("{vo}::2");
    for aql in [
        "SELECT c/uid/value, c FROM EHR e[ehr_id/value=$ehr] CONTAINS COMPOSITION c",
        "SELECT c/uid/value, c/name/value FROM EHR e CONTAINS COMPOSITION c",
        "SELECT c/uid/value, c/context/start_time/value \
         FROM EHR e[ehr_id/value=$ehr] CONTAINS COMPOSITION c \
         ORDER BY c/context/start_time/value DESC",
    ] {
        let rows = served(&pool, aql, ehr).await;
        assert!(
            !rows.is_empty() && rows.iter().all(|(locator, _)| *locator == head),
            "{aql}: every row names {head}\n{rows:#?}"
        );
    }
    let mut each = served(
        &pool,
        "SELECT v/uid/value FROM EHR e[ehr_id/value=$ehr] \
         CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c",
        ehr,
    )
    .await
    .into_iter()
    .map(|(locator, _)| locator)
    .collect::<Vec<_>>();
    each.sort();
    assert_eq!(
        each,
        [format!("{vo}::1"), head],
        "each version names itself"
    );
}

/// The access record of a query served after a content-unchanged update
/// reads the facts of the served version from the page, which holds them,
/// and reads no version row again (#7630).
#[tokio::test]
async fn the_served_facts_of_an_unchanged_update_come_from_the_page() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let (ehr, _) = updated_unchanged(&svc, &pool).await;
    let aql = format!(
        "SELECT c/uid/value, c/context/start_time/value \
         FROM EHR e[ehr_id/value='{}'] CONTAINS COMPOSITION c \
         ORDER BY c/context/start_time/value DESC",
        ehr.0
    );
    let prepared = aql_sql_with(&aql, &Params::default(), Vec::new(), Some(10));
    let mut tx = crate::storage_plans::explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar_with(
        sqlx::AssertSqlSafe(format!("{}{}", crate::storage_plans::EXPLAIN, prepared.sql)),
        prepared.values,
    )
    .fetch_one(&mut *tx)
    .await
    .expect("explain the statement");
    tx.rollback().await.expect("roll the explain back");
    let reread = crate::aql_single_ehr_buffers::loops_of(&plan[0]["Plan"], "version_hot", "v");
    assert!(
        reread == 0.0,
        "the served versions read {reread} version rows again"
    );
    let request = AqlQueryRequest {
        fetch: Some(10),
        ..AqlQueryRequest::default()
    };
    let rows = svc
        .execute_aql(&aql, None, &request)
        .await
        .expect("the query runs")
        .result_set
        .to_value()
        .expect("the result set serializes")["rows"]
        .clone();
    assert_eq!(
        rows[0][0].as_str().map(|uid| uid.ends_with("::2")),
        Some(true),
        "the row serves the new version: {rows}"
    );
}
