// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the two BRIN indexes on commit times cost a commit (#8266).
//!
//! A commit writes to such an index only while the range of pages its row
//! lands in is summarised: it raises the range's upper bound, one record.
//! `CREATE INDEX` summarises the range a table ends in, so the first range of
//! a new store is one. `VACUUM` leaves the range a table ends in alone until
//! the table has all its pages (PostgreSQL 18 and 19 `brin.c`,
//! `brinsummarize`, `include_partial`), so later commits write nothing. No
//! openEHR spec governs indexes: our own design.

use sqlx::PgPool;

use super::EHRS;
use super::wal::{Kind, REQUESTS, Window, kept};
use crate::access_evaluator_http::ehr_with_composition;

/// Each index with its table and the pages in one of its ranges.
const INDEXES: [(&str, &str, i32); 2] = [
    ("idx_version_hot_committed_brin", "version_hot", 128),
    ("idx_commit_audit_time_brin", "commit_audit_facts", 16),
];

/// The bytes of the record that raises a range's bound: the record and block
/// headers (44), the offset the tuple stands at (4) and the tuple of two
/// instants (24) (`brin_xlog.h`, `xl_brin_samepage_update`).
const RECORD: i64 = 72;

/// The records of `window` that touch the index `name`, and their bytes.
async fn written(pool: &PgPool, window: &Window, name: &str) -> (i64, i64) {
    sqlx::query_as(
        "SELECT /* statement_budget_own */ count(*), coalesce(sum(record_length), 0)::bigint \
           FROM (SELECT DISTINCT start_lsn, record_length \
                   FROM pg_get_wal_block_info($1::pg_lsn, $2::pg_lsn) \
                  WHERE resource_manager = 'BRIN' \
                    AND reldatabase = (SELECT oid FROM pg_database \
                                        WHERE datname = current_database()) \
                    AND relfilenode = pg_relation_filenode(('clinical.' || $3)::regclass)) w",
    )
    .bind(&window.from)
    .bind(&window.to)
    .bind(name)
    .fetch_one(pool)
    .await
    .expect("pg_walinspect reads")
}

/// A commit in a summarised range writes at most one record to each index, and
/// one in the range a table ends in after a `VACUUM` writes none.
#[tokio::test]
async fn a_commit_writes_to_a_commit_time_index_only_in_a_summarised_range() {
    let (_db, pool, _svc, app) = Box::pin(super::served()).await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_walinspect")
        .execute(&pool)
        .await
        .expect("pg_walinspect: a contrib module the server ships");
    kept(&pool).await;
    let mut made = Vec::new();
    for _ in 0..EHRS {
        made.push(ehr_with_composition(&app).await);
    }
    let commits = i64::try_from(REQUESTS).expect("a count");

    let first = Window::sent(&pool, &app, Kind::Write, &made).await;
    for (index, ..) in INDEXES {
        let (records, bytes) = written(&pool, &first, index).await;
        assert!(
            (1..=commits).contains(&records) && bytes <= records * RECORD,
            "{index}: {commits} commits in a new store's first range wrote {records} records, \
             {bytes} B, where each writes at most one of {RECORD} B"
        );
    }
    first.close().await;

    for (index, table, pages) in INDEXES {
        // The table's one range as a later one is: never summarised while it fills.
        sqlx::query("SELECT brin_desummarize_range(('clinical.' || $1)::regclass, 0)")
            .bind(index)
            .execute(&pool)
            .await
            .expect("the range is left unsummarised");
        sqlx::query(sqlx::AssertSqlSafe(format!("VACUUM clinical.{table}")))
            .execute(&pool)
            .await
            .expect("the table is vacuumed");
        let (held, rows): (i32, f32) = sqlx::query_as(
            "SELECT relpages, reltuples FROM pg_class WHERE oid = ('clinical.' || $1)::regclass",
        )
        .bind(table)
        .fetch_one(&pool)
        .await
        .expect("the table's size reads");
        assert!(
            held < pages,
            "{table}: its {held} pages are one part-full range"
        );
        eprintln!(
            "{index}: {rows} rows on {held} pages of a range of {pages}; the rows that fill the \
             first range are the only ones of a store that cost {RECORD} B each"
        );
    }

    let later = Window::sent(&pool, &app, Kind::Write, &made).await;
    for (index, ..) in INDEXES {
        let (records, bytes) = written(&pool, &later, index).await;
        assert_eq!(
            (records, bytes),
            (0, 0),
            "{index}: a VACUUM left the part-full range unsummarised, so a commit writes nothing"
        );
    }
    later.close().await;
}
