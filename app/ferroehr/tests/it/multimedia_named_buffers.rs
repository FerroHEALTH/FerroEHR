// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shared buffers one image costs a write that names it by its URI (#8712).
//!
//! The store holds EHRs of small compositions, each of which names one image, a
//! letterhead; one composition names a second image, and nobody a third. The
//! question which documents of one EHR name an image is explained three times
//! on one connection, and the last count is held to [`CEILING`]. It grows with
//! the documents of the EHR that name the image and not with those of others.
//! No openEHR spec governs the cost of a write: our own design.

use std::fmt::Write as _;

use serde_json::Value;

use ferroehr::service::FerroEhrService;
use ferroehr::service::version_update::WriteRequest;
use ferroehr::storage::blob_ref::NAMING_OBJECTS;
use openehr_rm::prelude::Composition;

use crate::fixtures::{composition, create_ehr};
use crate::typed_body::typed;

/// The EHRs of the store.
const EHRS: usize = 40;

/// The compositions of each EHR.
const COMPOSITIONS: usize = 25;

/// The most shared buffers the question may read for one image: it reads 14 for the
/// letterhead, 5 for the scan and 1 for an image nobody holds.
const CEILING: u64 = 20;

/// The same for the letterhead and a caller whose credential reads some templates: the
/// version of each document is asked for its template, in 67 to 89 buffers. The other
/// images stay under [`CEILING`].
const BOUNDED: u64 = 95;

#[tokio::test]
async fn the_look_for_a_named_image_reads_one_ehr() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let svc = FerroEhrService::new(&ferroehr::db::domain::DomainPools::from_shared(&pool));
    let body: Composition = typed(&composition("an invented note"));
    let mut chosen = None;
    for _ in 0..EHRS {
        let ehr = create_ehr(&svc).await;
        chosen.get_or_insert(ehr);
        for _ in 0..COMPOSITIONS {
            Box::pin(svc.create_composition(ehr, WriteRequest::new(body.clone())))
                .await
                .expect("a composition");
        }
    }
    let ehr = chosen.expect("an EHR");
    sqlx::query(
        "INSERT INTO clinical.blob_ref (vo_id, sys_version, uri) \
         SELECT vo_id, sys_version, 's3://media/letterhead' FROM clinical.version \
         WHERE kind = 'COMPOSITION'",
    )
    .execute(&pool)
    .await
    .expect("the letterhead");
    sqlx::query(
        "INSERT INTO clinical.blob_ref (vo_id, sys_version, uri) \
         SELECT vo_id, sys_version, 's3://media/scan' FROM clinical.blob_ref \
         WHERE vo_id = (SELECT vo_id FROM clinical.vo_head \
                        WHERE ehr_id = $1 AND kind = 'COMPOSITION' LIMIT 1)",
    )
    .bind(ehr.0)
    .execute(&pool)
    .await
    .expect("the scan");
    crate::storage_plans::analyze_as_autovacuum(&pool).await;

    let mut conn = ferroehr::db::acquire::acquire(&pool)
        .await
        .expect("a connection");
    let (mut report, mut over) = (String::new(), false);
    let asked = [("letterhead", COMPOSITIONS), ("scan", 1), ("nothing", 0)];
    for ((image, held), every) in asked
        .into_iter()
        .flat_map(|one| [(one, true), (one, false)])
    {
        // The documents name no template, so a caller who reads one template reads none.
        let expected = if every { held } else { 0 };
        let (mut buffers, mut rows) = (0, String::new());
        for _ in 0..3 {
            let explain = format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {NAMING_OBJECTS}");
            let plan: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(explain))
                .bind(ehr.0)
                .bind(vec![format!("s3://media/{image}")])
                .bind(every)
                .bind(vec!["another".to_owned()])
                .bind(vec!["^another::.*$".to_owned()])
                .bind(200_i64)
                .fetch_one(&mut *conn)
                .await
                .expect("the plan");
            let root = &plan[0]["Plan"];
            let read = |key: &str| root[key].as_u64().unwrap_or_default();
            buffers = read("Shared Hit Blocks") + read("Shared Read Blocks");
            rows = format!("{:.0}", root["Actual Rows"].as_f64().unwrap_or_default());
        }
        writeln!(
            report,
            "{image}, every template {every}: {buffers} buffers, {rows} rows"
        )
        .expect("a line");
        let most = if every || held < COMPOSITIONS {
            CEILING
        } else {
            BOUNDED
        };
        over |= buffers > most || rows != expected.to_string();
    }
    eprintln!("{report}");
    assert!(
        !over,
        "the look for an image reads past its ceiling:\n{report}"
    );
}
