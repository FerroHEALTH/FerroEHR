// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The read that finds an `ORGANISATION` by the identifier it is a provider by
//! takes one key of its index, however many the store holds. No openEHR spec
//! governs access paths: our own design.

use ferroehr::party_binding::grants::store::PROVIDER_HELD;
use serde_json::Value;
use uuid::Uuid;

use crate::storage_plans::{EXPLAIN, render, scans};

/// The organisations the store holds beside the one asked for.
const OTHERS: i32 = 20_000;

/// Among twenty thousand organisations the read goes through the index and
/// touches no more than a handful of pages.
#[tokio::test]
async fn an_organisation_is_found_by_its_identifier_in_one_key_read() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    sqlx::query(
        "INSERT INTO party.binding_provider (party_id, issuer, id) \
         SELECT gen_random_uuid(), 'urn:example:providers', n::text \
         FROM generate_series(1, $1) n",
    )
    .bind(OTHERS)
    .execute(&pool)
    .await
    .expect("the organisations");
    sqlx::query("VACUUM ANALYZE party.binding_provider")
        .execute(&pool)
        .await
        .expect("the statistics");
    let held = PROVIDER_HELD.replace("binding_provider", "party.binding_provider");
    let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("{EXPLAIN}{held}")))
        .bind("urn:example:providers")
        .bind("77")
        .bind(Uuid::now_v7())
        .fetch_one(&pool)
        .await
        .expect("the plan");
    let scans = scans(&plan);
    let indexes: Vec<_> = scans
        .iter()
        .filter_map(|scan| scan.index.as_deref())
        .collect();
    assert_eq!(
        indexes,
        ["ix_binding_provider_identifier"],
        "{}",
        render(&scans)
    );
    let pages = ["Shared Hit Blocks", "Shared Read Blocks"].map(|name| {
        plan.pointer(&format!("/0/Plan/{name}"))
            .and_then(Value::as_u64)
            .expect("the plan reports its buffers")
    });
    let pages: u64 = pages.iter().sum();
    println!("{pages} pages");
    assert!(pages <= 5, "{pages} pages:\n{}", render(&scans));
}
