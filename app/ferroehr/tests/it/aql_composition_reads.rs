// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A statement built for a caller whose `composition-` scopes cover some
//! templates serves no value of the `EHR_STATUS`, also where nothing refused
//! the query before it was built (#8752). The SMART on openEHR draft is silent
//! on how a scope bounds a query: our own design.

use std::sync::Arc;

use ferroehr::access_eval::condition::AccessCondition;
use ferroehr::aql::ir::Params;
use ferroehr::aql::lineage::ArchetypeLineage;
use ferroehr::aql::sql::composition_reads::CompositionReads;
use ferroehr::aql::sql::readers::{CareRelationships, EhrAccessReaders, PolicyParties};
use ferroehr::aql::sql::{EhrScopeKind, SqlCtx};
use ferroehr::config::profile::SpecProfile;
use ferroehr::service::ehr_index::types::SubjectRef;

use crate::aql_template_like::{commit, upload};
use crate::fixtures::{create_ehr_subject, service};

/// The template the caller reads.
const TEMPLATE: &str = "discharge_report.v1.0.0";

/// How many rows the statement of `aql` serves a caller of `reads`.
async fn rows(pool: &sqlx::PgPool, aql: &str, reads: CompositionReads) -> usize {
    let ast = openehr_query::parser::parse_str(aql).expect("the AQL parses");
    let params = Params::default();
    let ir = ferroehr::aql::plan(&ast, &params, SpecProfile::default()).expect("the AQL plans");
    let ctx = SqlCtx {
        ehr_ids: Vec::new(),
        ehr_scope_kind: EhrScopeKind::Named,
        ehr_access: AccessCondition::default(),
        limit: None,
        offset: None,
        archetype_lineage: Arc::new(ArchetypeLineage::default()),
        policy_parties: PolicyParties::Served,
        access_settings: EhrAccessReaders::Every,
        own_records: None,
        caseload: None,
        care_relationships: CareRelationships::default(),
        composition_reads: reads,
    };
    let prepared = ferroehr::aql::sql::build(&ir, &params, &ctx).expect("the AQL lowers");
    sqlx::query_with(sqlx::AssertSqlSafe(prepared.sql), prepared.values)
        .fetch_all(pool)
        .await
        .unwrap_or_else(|e| panic!("{aql}: {e}"))
        .len()
}

#[tokio::test]
async fn a_statement_for_some_templates_serves_no_value_of_the_ehr_status() {
    let (db, svc) = service().await;
    upload(&svc, TEMPLATE).await;
    let ehr = create_ehr_subject(&svc, &SubjectRef::person("synthetic-1", "synthetic")).await;
    commit(&svc, &ehr.to_string(), TEMPLATE).await;
    let pool = db.pool();
    let some = || CompositionReads::of_patterns([TEMPLATE]);
    let from = "FROM EHR e CONTAINS COMPOSITION c";
    let id = "e/ehr_status/subject/external_ref/id/value";
    assert_eq!(
        rows(&pool, &format!("SELECT c/uid/value {from}"), some()).await,
        1,
        "the caller reads the COMPOSITION"
    );
    for aql in [
        format!("SELECT CONCAT({id}, '') {from}"),
        format!("SELECT c/uid/value {from} WHERE {id} = 'synthetic-1'"),
        format!("SELECT c/uid/value {from} WHERE {id} LIKE 'synthetic*'"),
        format!("SELECT c/uid/value {from} WHERE e/ehr_status/is_queryable = true"),
        format!("SELECT c/uid/value {from} ORDER BY e/ehr_status/subject/external_ref/namespace"),
    ] {
        assert_eq!(rows(&pool, &aql, some()).await, 0, "{aql}");
        assert_eq!(
            rows(&pool, &aql, CompositionReads::Every).await,
            1,
            "{aql}: a caller of every template"
        );
    }
}
