// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The write-ahead log an access-log entry's intake writes, measured on a
//! real `PostgreSQL` through `pg_walinspect` (#7634).
//!
//! A read answers only once its entry is durable, so every byte the entry's
//! row and indexes put in the WAL is flushed before the response. The seed is
//! composition reads recorded one request at a time through the audit drain,
//! as the REST layer records them. No openEHR spec governs audit storage: our
//! own design.

use std::sync::Arc;
use std::time::Duration;

use ferroehr::access_log::checkpoint::Checkpoints;
use ferroehr::db::domain::DomainPools;
use ferroehr::system_log::event::{AuditEvent, EventActionCode, EventOutcome, ObjectClass};
use ferroehr::system_log::sender::{ResolvedSubject, SubjectLookup, SubjectResolver, start};
use ferroehr::versioning::signature::trust::TrustedCertificates;

/// The system the log records as.
const SYSTEM: &str = "cdr.example.org";

/// The reads the seed records, one request each.
const READS: u32 = 2_000;

/// The EHRs the seed reads.
const EHRS: u32 = 200;

/// The users who read them.
const USERS: u32 = 24;

/// The ceiling on the WAL data bytes a read's entry writes into the entry's
/// heap, TOAST and B-tree indexes (#7634).
const CEILING: i64 = 1_000;

/// The search-key index, whose pending list the chainer merges when its
/// rounds fall, so its WAL a read varies by run and is reported, not held.
const SEARCH_KEYS: &str = "audit.ix_access_log_entry_search_keys";

/// The EHR id of EHR `n`.
fn ehr(n: u32) -> String {
    format!("7d44b88c-4199-4bad-97dc-{n:012x}")
}

/// A resolver that names the subject of every EHR.
fn subjects() -> SubjectResolver {
    Arc::new(|ehr_id: String| {
        Box::pin(async move {
            SubjectLookup::Found(ResolvedSubject {
                id: format!("patient-{}", ehr_id.get(24..).unwrap_or_default()),
                namespace: Some("nl.example.patients".to_owned()),
            })
        })
    })
}

/// Read `n` of the seed: one composition of one EHR, by a user, with the
/// request id the REST layer gives every request.
fn read(n: u32) -> AuditEvent {
    let mut event = AuditEvent::new(
        EventActionCode::Read,
        ObjectClass::Composition,
        EventOutcome::Success,
    );
    event.user_id = format!("user-{}", n % USERS);
    event.client_ip = Some(format!("10.0.{}.{}", n % 7, n % 251));
    let ehr_id = ehr((n * 7919) % EHRS);
    event.object_id = Some(format!(
        "{}::{SYSTEM}::1",
        uuid::Uuid::from_u128((u128::from(n) << 64) | 0x4000_8000_0000_0000)
    ));
    event.ehr_id = Some(ehr_id);
    event.request_id = Some(uuid::Uuid::from_u128(u128::from(n) | (0x7000 << 64)).to_string());
    event.issuer = Some("ferroehr".to_owned());
    event.roles = vec!["USER".to_owned()];
    event
}

/// The WAL bytes each relation of this database took between `from` and
/// `to`, data and full page images, by the relation's name, a TOAST relation
/// named after its table; the clones of one template share their file
/// nodes, so the other databases' records are left out by their database.
///
/// `pg_walinspect` reads the WAL as far as it is flushed and cuts a later `to`
/// to that, so a record of its own is flushed first, and the WAL through `to`
/// with it (PostgreSQL 19 §9.28.6, `pg_logical_emit_message` with `flush`).
pub(crate) async fn wal_by_relation(
    pool: &sqlx::PgPool,
    from: &str,
    to: &str,
) -> Vec<(String, i64, i64)> {
    sqlx::query("SELECT pg_logical_emit_message(false, 'ferroehr.test', '', true)")
        .execute(pool)
        .await
        .expect("the WAL is flushed past the measured range");
    sqlx::query_as(
        "SELECT coalesce(t.oid::regclass::text || ' (toast)', \
                         pg_filenode_relation(0, b.relfilenode)::text, b.relfilenode::text), \
                sum(coalesce(b.block_data_length, 0))::bigint, \
                sum(coalesce(b.block_fpi_length, 0))::bigint \
           FROM pg_get_wal_block_info($1::pg_lsn, $2::pg_lsn, false) b \
           LEFT JOIN pg_class r ON r.oid = pg_filenode_relation(0, b.relfilenode) \
           LEFT JOIN pg_class t ON t.reltoastrelid = r.oid \
          WHERE b.relforknumber = 0 \
            AND b.reldatabase = (SELECT d.oid FROM pg_database d WHERE d.datname = current_database()) \
          GROUP BY 1 ORDER BY 2 + 3 DESC",
    )
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .expect("the WAL is read by relation")
}

/// A read's access-log entry writes no more than [`CEILING`] bytes of WAL
/// data into the entry's heap, TOAST and B-tree indexes, measured over
/// [`READS`] reads; full-page images are left out, since they follow the
/// checkpoints.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_read_entry_writes_no_more_than_its_wal_ceiling() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_walinspect")
        .execute(&pool)
        .await
        .expect("pg_walinspect is installed");
    let pools = DomainPools::from_shared(&pool);
    let config = ferroehr::system_log::config::AuditConfig {
        enabled: true,
        ..ferroehr::system_log::config::AuditConfig::default()
    };
    let (sender, drain) = start(config, Some(subjects()), pools.audit.clone())
        .await
        .expect("the audit drain starts");
    let signer =
        crate::access_log_checkpoint::keyring(&crate::access_log_checkpoint::generate_key());
    let checkpoints = Checkpoints::new(
        pools.audit.clone(),
        SYSTEM.to_owned(),
        signer,
        Arc::new(TrustedCertificates::default()),
    );
    assert!(sender.store().use_access_log(checkpoints.store().clone()));
    sender
        .record(vec![read(READS)], None)
        .await
        .expect("a first read warms the shared parts");
    let from: String = sqlx::query_scalar("SELECT pg_current_wal_insert_lsn()::text")
        .fetch_one(&pool)
        .await
        .expect("the LSN is read");
    for n in 0..READS {
        sender
            .record(vec![read(n)], None)
            .await
            .expect("the read is recorded");
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        let chained: i64 = sqlx::query_scalar("SELECT count(*) FROM audit.access_log_record")
            .fetch_one(&pool)
            .await
            .expect("the access log is counted");
        if chained > i64::from(READS) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{chained} chained");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    sqlx::query("SELECT audit.access_log_clean_pending()")
        .execute(&pool)
        .await
        .expect("the pending list is merged");
    let to: String = sqlx::query_scalar("SELECT pg_current_wal_insert_lsn()::text")
        .fetch_one(&pool)
        .await
        .expect("the LSN is read");
    let rows = wal_by_relation(&pool, &from, &to).await;
    let per = i64::from(READS);
    let mut entry = 0;
    for (relation, data, fpi) in &rows {
        println!(
            "wal {relation}: {} + {} B/read (data + full pages)",
            data.div_euclid(per),
            fpi.div_euclid(per)
        );
        if relation.contains("access_log_entry") && relation != SEARCH_KEYS {
            entry += data;
        }
    }
    let per_read = entry.div_euclid(per);
    println!("access_log_entry: {per_read} B of WAL per read");
    assert!(
        per_read <= CEILING,
        "a read's access-log entry writes {per_read} B of WAL, above {CEILING}"
    );
    drain.shutdown(Duration::from_secs(10)).await;
}
