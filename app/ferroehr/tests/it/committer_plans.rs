// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access path of a query that keeps the versions of a few committers
//! over the whole store (#8125), and of the range of commit times whose index
//! the same change replaced.
//!
//! No openEHR spec governs access paths: our own design.

use serde_json::Value;

use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::service::FerroEhrService;

use crate::fixtures::create_ehr;
use crate::service_aql_committer::{commit_as, person};
use crate::storage_plans::{
    EXPLAIN, Scan, analyze_as_autovacuum, aql_sql_with, explain_aql, render, scans,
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
    // Enough versions that reading them all costs far more than a few probes: at 300 the planner
    // took either way.
    for index in 0..1_200_usize {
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
    for (filter, expected, parties) in [
        ("= $one", 1.0, &["a-1"][..]),
        ("matches {$one, $two}", 2.0, &["a-1", "b-1"][..]),
    ] {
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
            ("commit_audit_facts", "idx_commit_audit_shared"),
            ("commit_audit_facts", "idx_commit_audit_committer"),
            ("version_hot", "idx_version_hot_commit_audit"),
        ] {
            assert!(
                indexes(&scans, relation).contains(&index),
                "{filter}: {relation} is read through {index}:\n{}",
                render(&scans)
            );
        }
        // The planner is given each party, so it weighs as many probes as there are.
        let condition = scans
            .iter()
            .find(|scan| scan.index.as_deref() == Some("idx_commit_audit_shared_committer"))
            .and_then(|scan| scan.index_cond.as_deref())
            .unwrap_or_default();
        assert!(
            parties.iter().all(|party| condition.contains(party)),
            "{filter}: the plan names {parties:?}: {condition}"
        );
    }
}

/// A range of commit times over the audits, as the admin statistics read it,
/// is served by the BRIN index over the append order of a store of some size.
#[tokio::test]
async fn a_range_of_commit_times_reads_the_block_ranges_it_falls_in() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    create_ehr(&svc).await;
    sqlx::query(
        "INSERT INTO commit_audit_facts (shared, change_type, time_committed) \
         SELECT (SELECT min(shared) FROM commit_audit_facts), '249', \
                now() - (20000 - i) * interval '1 minute' \
           FROM generate_series(1, 20000) AS i",
    )
    .execute(&pool)
    .await
    .expect("store the audits of two weeks");
    sqlx::query("VACUUM (ANALYZE) commit_audit_facts")
        .execute(&pool)
        .await
        .expect("summarise the audits");

    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{EXPLAIN}SELECT a.id FROM commit_audit_facts a \
         WHERE a.time_committed >= now() - interval '10 minutes'"
    )))
    .fetch_one(&pool)
    .await
    .expect("explain the range of commit times");
    let scans = scans(&plan);
    assert!(
        indexes(&scans, "commit_audit_facts").contains(&"idx_commit_audit_time_brin"),
        "the range is read through the index:\n{}",
        render(&scans)
    );
}
