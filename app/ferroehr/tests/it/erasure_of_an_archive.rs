// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the erasure of an EHR reads of a large archive of others (#8775): GDPR Art. 17
//! has it done without undue delay, however many records the cold tier holds. No openEHR
//! spec governs a physical deletion or an index: our own design.

use ferroehr::db::acquire::acquire;
use ferroehr::ids::EhrId;
use ferroehr::storage::erasure;
use sqlx::{Connection as _, PgPool};

use crate::fixtures::{create_ehr, service};
use crate::moved_document_erased::sent;
use crate::stated_commit_texts::in_schema;

/// Archives `versions` more versions of others, each attested and in a CONTRIBUTION of
/// its own, and has the planner and the counts of [`archive_buffers`] know them.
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
        "SELECT pg_stat_force_next_flush()",
    ] {
        sqlx::query(sql).execute(&mut *conn).await.expect(sql);
    }
}

/// The buffers read so far of the versions and attestations in the cold tier, and the
/// pages these tables have.
pub(crate) async fn archive_buffers(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as(
        "SELECT sum(coalesce(s.heap_blks_read, 0) + coalesce(s.heap_blks_hit, 0) \
                    + coalesce(s.idx_blks_read, 0) + coalesce(s.idx_blks_hit, 0))::bigint, \
                sum(pg_relation_size(s.relid) / 8192)::bigint \
           FROM pg_statio_user_tables s WHERE s.schemaname = 'clinical' \
            AND s.relname IN ('version_cold', 'vo_attestation_cold')",
    )
    .fetch_one(pool)
    .await
    .expect("the statistics read")
}

/// The buffers the statements of `admin_ehr_delete` for `ehr` read of the archive. They run
/// on a connection of the case, which can publish its counts at once.
async fn read_to_erase(pool: &PgPool, ehr: EhrId) -> i64 {
    let mut conn = acquire(pool).await.expect("a connection");
    let (before, _) = archive_buffers(pool).await;
    let mut tx = conn.begin().await.expect("a transaction");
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
    tx.commit().await.expect("the commit");
    sqlx::query("SELECT pg_stat_force_next_flush()")
        .execute(&mut *conn)
        .await
        .expect("the counts are published");
    archive_buffers(pool).await.0 - before
}

#[tokio::test]
async fn an_erasure_costs_the_same_beside_a_larger_archive() {
    let (db, svc) = service().await;
    let pool = db.pool();
    let mut read = Vec::new();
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
            read.push(read_to_erase(&pool, ehr).await);
        }
    }
    let (_, pages) = archive_buffers(&pool).await;
    let [hot, cold, hot_later, cold_later] = read[..] else {
        panic!("four erasures: {read:?}");
    };
    assert!(
        cold > hot,
        "the versions of an archived EHR lie there: {read:?}"
    );
    assert!(
        hot_later * 2 <= hot * 3 && cold_later * 2 <= cold * 3,
        "the archive grew fourfold to {pages} pages, the erasures read {read:?}"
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
    assert!(bytes <= 96, "{bytes} bytes for a version and its attestation");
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
