// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the erasure of an EHR reads of a large archive of others (#8775): GDPR Art. 17
//! has it done without undue delay, however many records the cold tier holds. No openEHR
//! spec governs a physical deletion or an index: our own design.

use ferroehr::db::acquire::acquire;
use ferroehr::ids::EhrId;
use ferroehr::storage::erasure;
use sqlx::{Connection as _, PgConnection, PgPool};

use crate::fixtures::{create_ehr, service};
use crate::moved_document_erased::sent;
use crate::stated_commit_texts::in_schema;

/// Archives `versions` more versions of others, each attested and in a CONTRIBUTION of
/// its own, and has the planner know them.
pub(crate) async fn archive_of_others(pool: &PgPool, versions: u32) {
    let sql = format!(
        "ALTER TABLE version_cold SET (autovacuum_enabled = false); \
         ALTER TABLE vo_attestation_cold SET (autovacuum_enabled = false); \
         CREATE TEMPORARY TABLE other ON COMMIT DROP AS \
           SELECT gen_random_uuid() AS vo_id, gen_random_uuid() AS contribution_id, \
                  gen_random_uuid() AS commit_audit_id FROM generate_series(1, {versions}); \
         INSERT INTO contribution (id, commit_audit_id) \
           SELECT contribution_id, commit_audit_id FROM other; \
         INSERT INTO version (tier, vo_id, kind, sys_version, trunk_version, \
                creating_system_id, contribution_id, commit_audit_id, committed_at) \
           SELECT 'cold', vo_id, 'COMPOSITION', 1, 1, 'other.example', contribution_id, \
                  commit_audit_id, now() FROM other; \
         INSERT INTO vo_attestation (tier, vo_id, sys_version, contribution_id, \
                at_committal, data) \
           SELECT 'cold', vo_id, 1, contribution_id, false, '{{}}' FROM other"
    );
    in_schema(pool, "clinical", &sql).await;
    let mut conn = acquire(pool).await.expect("a connection");
    for sql in [
        "ANALYZE clinical.contribution",
        "ANALYZE clinical.version",
        "ANALYZE clinical.vo_attestation",
    ] {
        sqlx::query(sql).execute(&mut *conn).await.expect(sql);
    }
}

/// The buffers this session has read of the versions and attestations in the cold tier with
/// their indexes, and the pages these tables have. A session publishes what it counted
/// between two transactions, so both ends of a measurement lie in one.
pub(crate) async fn archive_buffers(tx: &mut PgConnection) -> (i64, i64) {
    sqlx::query_as(
        "SELECT coalesce(sum(pg_stat_get_xact_blocks_fetched(c.oid)), 0)::bigint, \
                sum(pg_relation_size(c.oid) / 8192) FILTER (WHERE c.relkind = 'r')::bigint \
           FROM pg_class c LEFT JOIN pg_index i ON i.indexrelid = c.oid \
          WHERE coalesce(i.indrelid, c.oid) IN ('clinical.version_cold'::regclass, \
                                                'clinical.vo_attestation_cold'::regclass)",
    )
    .fetch_one(tx)
    .await
    .expect("the statistics read")
}

/// The buffers the statements of `admin_ehr_delete` for `ehr` read of the archive, and its
/// pages. They run in a transaction of the case, which can ask for its counts.
async fn read_to_erase(pool: &PgPool, ehr: EhrId) -> (i64, i64) {
    let mut conn = acquire(pool).await.expect("a connection");
    let mut tx = conn.begin().await.expect("a transaction");
    let (before, pages) = archive_buffers(&mut tx).await;
    erasure::lock_ehrs(&mut tx, &[ehr]).await.expect("locked");
    erasure::ehr_blob_uris(&mut tx, &[ehr])
        .await
        .expect("its images");
    let (removed, audits) = erasure::delete_ehrs(&mut tx, &[ehr], None)
        .await
        .expect("the EHR goes");
    assert_eq!(removed, [ehr], "the EHR stood");
    assert!(audits.len() > 2, "each CONTRIBUTION has one: {audits:?}");
    erasure::delete_commit_audits(&mut tx, &audits)
        .await
        .expect("its audits go");
    let (after, _) = archive_buffers(&mut tx).await;
    tx.commit().await.expect("the commit");
    (after - before, pages)
}

#[tokio::test]
async fn an_erasure_costs_the_same_beside_a_larger_archive() {
    let (db, svc) = service().await;
    let pool = db.pool();
    let (mut read, mut pages) = (Vec::new(), 0);
    for others in [10_000, 30_000] {
        archive_of_others(&pool, others).await;
        for archived in [false, true] {
            let ehr = create_ehr(&svc).await;
            for name in ["One", "Two"] {
                sent(&svc, &pool, ehr, "Ward Engine", &[name]).await;
            }
            if archived {
                svc.archive_ehrs(&[ehr]).await.expect("archived");
            }
            let (buffers, of) = read_to_erase(&pool, ehr).await;
            read.push(buffers);
            pages = of;
        }
    }
    let [hot, cold, hot_later, cold_later] = read[..] else {
        panic!("four erasures: {read:?}");
    };
    assert!(
        hot_later * 2 <= hot * 3 && cold_later * 2 <= cold * 3,
        "the archive grew fourfold to {pages} pages, the erasures read {read:?}"
    );
    assert!(
        cold > hot,
        "the versions of an archived EHR lie there: {read:?}"
    );
    assert!(
        cold_later * 4 < pages,
        "{read:?} buffers read of an archive of {pages} pages"
    );
    let bytes: i64 = sqlx::query_scalar(
        "SELECT sum(pg_relation_size(name::regclass) / 40000)::bigint FROM unnest(ARRAY[ \
             'clinical.idx_version_cold_commit_audit', \
             'clinical.idx_vo_attestation_cold_contribution']) AS t (name)",
    )
    .fetch_one(&pool)
    .await
    .expect("the size of the indexes");
    assert!(
        bytes <= 96,
        "{bytes} bytes for a version and its attestation"
    );
}

/// The guard of an audit that something else still names holds in the cold tier too.
#[tokio::test]
async fn an_audit_an_archived_version_names_is_not_deleted() {
    let (db, svc) = service().await;
    let pool = db.pool();
    let ehr = create_ehr(&svc).await;
    let documents = sent(&svc, &pool, ehr, "Ward Engine", &["One"]).await;
    svc.archive_ehrs(&[ehr]).await.expect("archived");
    let audits =
        sqlx::query_scalar("SELECT commit_audit_id FROM clinical.version WHERE vo_id = $1")
            .bind(documents[0])
            .fetch_all(&pool)
            .await
            .expect("its audit");
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut tx = conn.begin().await.expect("a transaction");
    let refused = erasure::delete_commit_audits(&mut tx, &audits).await;
    assert!(refused.is_err(), "a version still names it");
}
