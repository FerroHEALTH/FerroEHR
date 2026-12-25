// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The read of the EHRs whose settings set one of a caller's parties aside
//! (#7263), against a store of [`SETTINGS`] settings rows: it finds its rows
//! by `ix_access_settings_facts` and touches a stated number of shared
//! buffers, which a scan of the settings rows would exceed many times over.
//! The plan and the buffers are read with `EXPLAIN (ANALYZE, BUFFERS, FORMAT
//! JSON)` (<https://www.postgresql.org/docs/19/sql-explain.html>), under the
//! planner's own choice. No openEHR spec governs storage access paths: our
//! own design.

use serde_json::Value;
use sqlx::{Executor as _, PgPool};

use ferroehr::service::ehr_index::types::SubjectRef;
use ferroehr::storage::access_projection::EhrSubject;
use ferroehr::storage::subject_ehrs::{SUBJECTS_NAMING_SQL, naming_probes, subjects_naming};

/// The settings rows the store holds besides the one EHR's.
const SETTINGS: i64 = 50_000;
/// The rows one seeding statement writes, so that none grows with the store.
const CHUNK: i64 = 10_000;
/// The shared buffers the read may touch: the GIN metapage, at most three
/// levels of its entry tree and a posting page, the settings row's heap page,
/// and at most three levels of `ehr`'s primary key with its heap page, with
/// room for one more level of each tree.
const BUFFERS: f64 = 16.0;

/// The fact string of the EHR `ehr`'s settings that names `party`.
async fn fact_naming(pool: &PgPool, ehr: ferroehr::ids::EhrId, party: uuid::Uuid) -> String {
    let facts: Vec<String> = sqlx::query_scalar(
        "SELECT f #>> '{}' FROM access_settings s, jsonb_array_elements(s.facts) f \
         WHERE s.ehr_id = $1 AND jsonb_typeof(f) = 'string'",
    )
    .bind(ehr.0)
    .fetch_all(pool)
    .await
    .expect("the settings facts read");
    facts
        .into_iter()
        .find(|fact| fact.contains(&party.to_string()))
        .unwrap_or_else(|| panic!("a fact of the settings names the gate-keeper {party}"))
}

/// Seeds [`SETTINGS`] settings rows, each a clone of the EHR `ehr`'s row
/// under an EHR of its own whose one fact names a party of its own, then
/// vacuums the projection, which moves the index's pending entries into its
/// tree as autovacuum does, and takes its statistics.
async fn seed(pool: &PgPool, ehr: ferroehr::ids::EhrId) {
    let mut from = 1_i64;
    while from <= SETTINGS {
        let to = (from + CHUNK - 1).min(SETTINGS);
        sqlx::query(
            "INSERT INTO access_settings (ehr_id, vo_id, sys_version, held_closed, \
                 default_access, settings, class_id, facts) \
             SELECT md5('settings-ehr-' || n)::uuid, s.vo_id, s.sys_version, false, \
                    s.default_access, s.settings, s.class_id, \
                    jsonb_build_array(md5('settings-party-' || n)::uuid::text) \
             FROM access_settings s, generate_series($2::bigint, $3::bigint) AS n \
             WHERE s.ehr_id = $1",
        )
        .bind(ehr.0)
        .bind(from)
        .bind(to)
        .execute(pool)
        .await
        .expect("seed the settings rows");
        from = to + 1;
    }
    pool.execute("VACUUM (ANALYZE) access_settings")
        .await
        .expect("vacuum and analyze the settings projection");
}

/// The `EXPLAIN (FORMAT JSON)` document of [`SUBJECTS_NAMING_SQL`] for
/// `parties`, executed.
async fn explained(pool: &PgPool, parties: &[String]) -> Value {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{}{SUBJECTS_NAMING_SQL}",
        crate::storage_plans::EXPLAIN
    )))
    .bind(naming_probes(parties))
    .fetch_one(pool)
    .await
    .expect("explain the read")
}

/// Among [`SETTINGS`] settings rows, the read of the EHRs whose settings name
/// a party finds its one row by the facts index, answers that EHR's subject,
/// and stays within [`BUFFERS`].
#[tokio::test]
async fn the_ehrs_naming_a_party_are_found_by_index_among_many_settings() {
    let (db, svc, _, guardian) = crate::service_ehr_access::setup().await;
    let pool = db.pool();
    let subject = SubjectRef::person("PATIENT-FACTS", "test.patients");
    let ehr = crate::fixtures::create_ehr_subject(&svc, &subject).await;
    let current = svc
        .ehr_object_latest_meta(ehr, ferroehr::service::ehr::object::EhrObject::Access)
        .await
        .expect("the EHR_ACCESS reads")
        .expect("a current EHR_ACCESS version")
        .uid;
    svc.commit_ehr_access_settings(ehr, &current, crate::service_ehr_access::kept(guardian))
        .await
        .expect("the settings naming the guardian commit");
    let party = fact_naming(&pool, ehr, guardian).await;
    seed(&pool, ehr).await;

    let found = subjects_naming(&pool, std::slice::from_ref(&party))
        .await
        .expect("the read answers");
    assert_eq!(
        found,
        vec![EhrSubject::new(
            subject.namespace.clone(),
            subject.id.clone()
        )],
        "the one EHR whose settings name the guardian"
    );

    let explain = explained(&pool, std::slice::from_ref(&party)).await;
    let scans = crate::storage_plans::scans(&explain);
    let plan = explain
        .get(0)
        .and_then(|root| root.get("Plan"))
        .expect("an EXPLAIN (FORMAT JSON) document carries its plan");
    let settings: Vec<_> = scans
        .iter()
        .filter(|scan| scan.relation == "access_settings")
        .collect();
    assert!(
        !settings.is_empty()
            && settings
                .iter()
                .all(|scan| scan.index.as_deref() == Some("ix_access_settings_facts")),
        "the settings rows are found by the facts index: {scans:#?}"
    );
    let touched = ["Shared Hit Blocks", "Shared Read Blocks"]
        .iter()
        .filter_map(|key| plan.get(*key).and_then(Value::as_f64))
        .sum::<f64>();
    let pages: i32 =
        sqlx::query_scalar("SELECT relpages FROM pg_class WHERE oid = 'access_settings'::regclass")
            .fetch_one(&pool)
            .await
            .expect("the projection's pages");
    assert!(
        touched <= BUFFERS,
        "the read touched {touched} shared buffers (<= {BUFFERS}); the projection holds \
         {pages} pages: {plan:#}"
    );
    assert!(
        f64::from(pages) > 10.0 * BUFFERS,
        "the store is large enough that a scan of it would exceed the budget tenfold: {pages} \
         pages"
    );
}
