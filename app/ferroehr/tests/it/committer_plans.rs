// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access path of a query that keeps the versions of a few committers
//! over the whole store (#8125), and of the range of commit times whose index
//! the same change replaced.
//!
//! No openEHR spec governs access paths: our own design.

use serde_json::{Value, json};

use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::service::FerroEhrService;

use crate::fixtures::create_ehr;
use crate::service_aql_committer::{commit_as, person};
use crate::storage_plans::{
    EXPLAIN, Scan, analyze_as_autovacuum, aql_sql_with, explain_aql, explain_tx, render, scans,
};

/// The indexes the scans of `relation` read.
fn indexes<'a>(scans: &'a [Scan], relation: &str) -> Vec<&'a str> {
    scans
        .iter()
        .filter(|scan| scan.relation == relation)
        .filter_map(|scan| scan.index.as_deref())
        .collect()
}

/// A query for the versions two parties committed starts at those parties.
///
/// Among the commits of many it reads the parts that hold those committers, the
/// audits of those parts and the versions of those audits, each through its
/// index, and answers their versions alone, newest first.
#[tokio::test]
async fn the_versions_of_a_few_committers_are_reached_through_them() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let mut ehrs = Vec::new();
    for _ in 0..4 {
        ehrs.push(create_ehr(&svc).await);
    }
    for index in 0..60_usize {
        let committer = person(&format!("P{index}"), &format!("other-{index}"));
        commit_as(&svc, ehrs[index % ehrs.len()], committer).await;
    }
    for id in ["a-1", "b-1"] {
        commit_as(&svc, ehrs[0], person("Named", id)).await;
    }
    analyze_as_autovacuum(&pool).await;

    let params = Params::default()
        .with("one", ParamValue::Str("a-1".to_owned()))
        .with("two", ParamValue::Str("b-1".to_owned()));
    for (filter, expected) in [("= $one", 1.0), ("matches {$one, $two}", 2.0)] {
        let aql = format!(
            "SELECT v/commit_audit/time_committed/value, v/contribution/id/value \
             FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
             WHERE v/commit_audit/committer/external_ref/id/value {filter} \
             ORDER BY v/commit_audit/time_committed/value DESC"
        );
        let plan = explain_aql(&pool, aql_sql_with(&aql, &params, Vec::new(), Some(20))).await;
        let answered = plan
            .pointer("/0/Plan/Actual Rows")
            .and_then(Value::as_f64)
            .expect("the root plan node reports its rows");
        let scans = scans(&plan);
        assert!(
            (answered - expected).abs() < f64::EPSILON,
            "{filter}: {answered} rows:\n{}",
            render(&scans)
        );
        for (relation, index) in [
            ("commit_audit_shared", "idx_commit_audit_shared_committer"),
            ("commit_audit_facts", "idx_commit_audit_shared_time"),
            ("commit_audit_facts", "idx_commit_audit_committer"),
            ("version_hot", "idx_version_hot_commit_audit"),
        ] {
            assert!(
                indexes(&scans, relation).contains(&index),
                "{filter}: {relation} is read through {index}:\n{}",
                render(&scans)
            );
        }
    }
}

/// A range of commit times over the audits, as the admin statistics read it,
/// is served by the index that leads with the shared part, by a skip scan
/// over the parts (`PostgreSQL` 18, "Multicolumn Indexes").
#[tokio::test]
async fn a_range_of_commit_times_reads_the_index_of_the_shared_parts() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let ehr = create_ehr(&svc).await;
    for _ in 0..20 {
        commit_as(
            &svc,
            ehr,
            json!({ "_type": "PARTY_IDENTIFIED", "name": "one" }),
        )
        .await;
    }
    analyze_as_autovacuum(&pool).await;

    let mut tx = explain_tx(&pool).await;
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}SELECT a.id FROM commit_audit_facts a \
         WHERE a.time_committed >= now() + interval '1 hour'"
    )))
    .fetch_one(&mut *tx)
    .await
    .expect("explain the range of commit times");
    tx.rollback().await.expect("roll the explain back");
    let scans = scans(&plan);
    assert!(
        indexes(&scans, "commit_audit_facts").contains(&"idx_commit_audit_shared_time"),
        "the range is read through the index:\n{}",
        render(&scans)
    );
}
