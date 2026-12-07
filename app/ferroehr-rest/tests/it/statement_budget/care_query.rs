// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a demographic query over `PARTY_RELATIONSHIP` costs as the care
//! census grows (#7223): a clinician who reads only the subjects she cares
//! for has her care relationships judged before the statement, so the
//! statements of her query, and the rows they return, stay the same when the
//! store holds many more subjects in other carers' care. No openEHR spec
//! governs the statements of a request: our own design.

use http::StatusCode;
use serde_json::json;
use sqlx::PgPool;

use crate::common::{self, BASE, EXT};
use crate::hospital::world::{
    PATIENTS, PURPOSE, World, call, care, credential, day, party_ref, text,
};

/// The subjects put in another team's care between the two measurements.
const CENSUS: usize = 30;

/// The measured queries at each census.
const REQUESTS: i64 = 5;

/// The statements and the rows they returned in this test's database, its
/// own reads left out, as `pg_stat_statements` counts them.
async fn counted(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as(
        "SELECT /* statement_budget_own */ coalesce(sum(calls), 0)::bigint, \
         coalesce(sum(rows), 0)::bigint FROM pg_stat_statements \
         WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND toplevel AND query NOT LIKE '%statement_budget_own%' \
         AND query NOT LIKE '%pg_stat_statements%'",
    )
    .fetch_one(pool)
    .await
    .expect("pg_stat_statements reads")
}

/// Dr Jansen's query of every `PARTY_RELATIONSHIP`, declaring treatment:
/// the statements and the rows of [`REQUESTS`] of them, after one more.
async fn measured(world: &World) -> (i64, i64) {
    let body = json!({ "q": "SELECT r/uid/value FROM PARTY_RELATIONSHIP r" });
    let send = || async {
        let (status, _, answer) = common::send(
            &world.app,
            common::req("POST", format!("{BASE}/query/aql"))
                .auth(credential("jansen"))
                .accept("application/json")
                .header(PURPOSE, "TREAT")
                .json(body.to_string())
                .build(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        super::drained(&world.pool).await;
    };
    send().await;
    let before = counted(&world.pool).await;
    for _ in 0..REQUESTS {
        send().await;
    }
    let after = counted(&world.pool).await;
    (after.0 - before.0, after.1 - before.1)
}

/// Puts [`CENSUS`] new patients, each with an EHR, in the psychiatry team's
/// care, which Dr Jansen is no member of.
async fn census(world: &World) {
    for n in 0..CENSUS {
        let person = common::shipped_patient(
            &world.svc,
            (PATIENTS, &format!("census-{n}-login")),
            &format!("Census Patient {n}"),
        )
        .await;
        ehr_of(world, &person).await;
        let relationship = care(
            "ATND",
            &person,
            &world.teams["Psychiatry"],
            (&day(-1), None),
        );
        let created = call(
            &world.app,
            "client:adt",
            "POST",
            &format!("{EXT}/demographic/person/{person}/care_relationship"),
            None,
            Some(&relationship),
        )
        .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    }
}

/// `root` creates the EHR whose subject is the `PERSON` `person`, declaring
/// the hospital's operations, which the policy asks of every write.
async fn ehr_of(world: &World, person: &str) {
    let status = json!({
        "_type": "EHR_STATUS",
        "archetype_node_id": "openEHR-EHR-EHR_STATUS.generic.v1",
        "archetype_details": { "_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-EHR_STATUS.generic.v1" } },
        "name": text("EHR Status"),
        "subject": { "_type": "PARTY_SELF", "external_ref": party_ref("PERSON", person) },
        "is_queryable": true,
        "is_modifiable": true
    });
    let created = call(
        &world.app,
        "root",
        "POST",
        &format!("{BASE}/ehr"),
        Some("HOPERAT"),
        Some(&status),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "EHR: {}", created.body);
}

/// A clinician's demographic query costs the same statements and returns
/// the same rows whatever the size of the care census.
#[tokio::test]
async fn a_care_relationship_query_costs_what_the_caller_reads_not_the_census() {
    let world = Box::pin(crate::hospital::build::world()).await;
    super::listening(&world.db, &world.svc).await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .execute(&world.pool)
        .await
        .expect("the server loads pg_stat_statements (shared_preload_libraries)");
    let (small_calls, small_rows) = measured(&world).await;
    census(&world).await;
    let (large_calls, large_rows) = measured(&world).await;
    // One more statement per request is noise of the background lanes; the
    // census would add a fact row, and an EHR row, per subject per request.
    assert!(
        large_calls <= small_calls + REQUESTS,
        "the statements grew with the census: {small_calls} at the start, {large_calls} after \
         {CENSUS} more subjects in care"
    );
    let census_rows = i64::try_from(CENSUS).expect("a small census") * REQUESTS;
    assert!(
        large_rows < small_rows + census_rows,
        "the rows read grew with the census: {small_rows} at the start, {large_rows} after \
         {CENSUS} more subjects in care"
    );
}
