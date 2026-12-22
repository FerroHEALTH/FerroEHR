// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The write-ahead log the access log writes per entry (#5968, #6010, #6242):
//! the row records of its relations, read with `pg_walinspect` for the
//! test's own database, so the other tests on the shared server do not count.
//! The sealer's and the frontier's records, written about once a minute and
//! once a second whatever the entries, are left out, so the count does not
//! depend on how the rounds fall among the requests. The server runs without
//! full-page writes, as the testkit container and CI's server do. No openEHR
//! spec governs audit storage: our own design.

use std::fmt::Write as _;

use axum::Router;
use http::StatusCode;
use sqlx::PgPool;

use super::{BASE, EHRS, drained, entries, population, single};
use crate::access_evaluator_http::{ehr_with_composition, send};

/// The requests of each kind measured.
pub(super) const REQUESTS: u64 = 20;

/// The most WAL bytes one access-log entry writes, its row and its search
/// indexes, by kind of request (#6322, #7552).
// NOTE: owner decision of 2026-12-12 (#7552), an access record's budget is its whole write, set at
// the measured figure with the suite's 16 bytes; no copy of it runs off the request path.
const CEILINGS: [(Kind, u64); 4] = [
    (Kind::Read, 1306),
    (Kind::Single, 1324),
    (Kind::Population, 811),
    (Kind::Write, 1487),
];

/// A kind of request, and how to send one.
#[derive(Clone, Copy)]
pub(super) enum Kind {
    /// A composition read as the nurse.
    Read,
    /// A single-EHR AQL query.
    Single,
    /// A population AQL query.
    Population,
    /// A composition commit as the administrator.
    Write,
}

impl Kind {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Read => "composition read",
            Self::Single => "single-EHR AQL",
            Self::Population => "population AQL",
            Self::Write => "composition commit",
        }
    }

    pub(super) async fn send(self, app: &Router, ehr: &str, vo: &str) {
        let (status, body) = match self {
            Self::Read => {
                send(
                    app,
                    "GET",
                    &format!("{BASE}/ehr/{ehr}/composition/{vo}"),
                    "nurse",
                    None,
                    None,
                )
                .await
            }
            Self::Single | Self::Population => {
                let body = if matches!(self, Self::Single) {
                    single(ehr)
                } else {
                    population(ehr)
                };
                send(
                    app,
                    "POST",
                    &format!("{BASE}/query/aql"),
                    "nurse",
                    None,
                    Some(("application/json", body)),
                )
                .await
            }
            Self::Write => {
                send(
                    app,
                    "POST",
                    &format!("{BASE}/ehr/{ehr}/composition"),
                    "root",
                    None,
                    Some((
                        "application/json",
                        crate::common::ips_canonical_composition().to_string(),
                    )),
                )
                .await
            }
        };
        assert!(
            status == StatusCode::OK || status == StatusCode::CREATED,
            "{}: {status} {body}",
            self.name()
        );
    }
}

/// A temporary physical replication slot on a connection of its own, which
/// keeps the WAL from its creation on until [`Keeper::release`]: the shared
/// server's other tests write WAL fast enough that a checkpoint may recycle a
/// segment a measurement reads before it is read (`58P01`, #6035, #7280).
pub(super) struct Keeper(ferroehr::db::acquire::Checkout);

impl Keeper {
    /// Creates the slot, reserving the WAL from the current position on.
    pub(super) async fn hold(pool: &PgPool) -> Self {
        let mut keeper = ferroehr::db::acquire::acquire(pool)
            .await
            .expect("a connection for the slot");
        sqlx::query(
            "SELECT /* statement_budget_own */ pg_create_physical_replication_slot( \
             'statement_budget_wal_' || pg_backend_pid(), true, true)",
        )
        .execute(&mut *keeper)
        .await
        .expect("a temporary slot keeps the measured WAL");
        Self(keeper)
    }

    /// Drops the slot, once every reading of the kept WAL is done.
    pub(super) async fn release(mut self) {
        sqlx::query(
            "SELECT /* statement_budget_own */ pg_drop_replication_slot( \
             'statement_budget_wal_' || pg_backend_pid())",
        )
        .execute(&mut *self.0)
        .await
        .expect("the slot drops");
    }
}

/// A window of [`REQUESTS`] requests of one kind: the WAL positions before
/// and after them, flushed, with the temporary slot that keeps its segments
/// until [`Window::close`].
pub(super) struct Window {
    pub(super) from: String,
    pub(super) to: String,
    keeper: Keeper,
}

impl Window {
    /// Sends [`REQUESTS`] requests of `kind` over `made`, the access log
    /// drained after them.
    pub(super) async fn sent(
        pool: &PgPool,
        app: &Router,
        kind: Kind,
        made: &[(String, String)],
    ) -> Self {
        let keeper = Keeper::hold(pool).await;
        let from = insert_lsn(pool).await;
        for (_, (ehr, vo)) in (0..REQUESTS).zip(made.iter().cycle()) {
            kind.send(app, ehr, vo).await;
        }
        drained(pool).await;
        let to = insert_lsn(pool).await;
        flushed(pool, &to).await;
        Self { from, to, keeper }
    }

    /// Drops the slot.
    pub(super) async fn close(self) {
        self.keeper.release().await;
    }
}

/// Refuses a server that does not count every statement
/// ([`testkit::statements::require_counting`]), or keeps less than 1 GB of
/// past WAL: a checkpoint during
/// a parallel run then removes a segment between a window's two positions,
/// and `pg_walinspect` cannot read it (`58P01`, #6035). The testkit container
/// and CI's server set it (`tools/testkit/src/server_settings.rs`,
/// `docker/ci-postgres/Dockerfile`).
pub(super) async fn kept(pool: &PgPool) {
    testkit::statements::require_counting(pool)
        .await
        .expect("the server counts every statement");
    let kept: i64 = sqlx::query_scalar(
        "SELECT /* statement_budget_own */ pg_size_bytes(current_setting('wal_keep_size'))",
    )
    .fetch_one(pool)
    .await
    .expect("wal_keep_size reads");
    assert!(
        kept >= 1 << 30,
        "the test server keeps {kept} bytes of past WAL, so a checkpoint can remove a segment a \
         WAL budget reads: start it with wal_keep_size=1GB, as docker/ci-postgres/Dockerfile does \
         (remove a testkit container started \
         before #6035, `docker rm -f -v ferroehr-testkit-pg19`, and the next run starts one that \
         does)"
    );
}

/// The current WAL insert position, as text.
pub(super) async fn insert_lsn(pool: &PgPool) -> String {
    sqlx::query_scalar("SELECT /* statement_budget_own */ pg_current_wal_insert_lsn()::text")
        .fetch_one(pool)
        .await
        .expect("the insert position reads")
}

/// The current instant on the server, which [`inline_bodies`] reads a
/// request's window by.
pub(super) async fn now(pool: &PgPool) -> jiff_sqlx::Timestamp {
    sqlx::query_scalar("SELECT /* statement_budget_own */ clock_timestamp()")
        .fetch_one(pool)
        .await
        .expect("the server's clock reads")
}

/// Whether `relation` is a TOAST table or its index, where a body too large
/// for its row is stored.
pub(super) fn toast_relation(relation: &str) -> bool {
    relation.starts_with("pg_toast")
}

/// The bytes the bodies of the clinical and party versions committed from
/// `from` (until `to`) add to their rows' heap insert records, for every body
/// stored in its row ([`body_span`]).
///
/// A body is the version's content. One too large for its row goes to a
/// TOAST table ([`toast_relation`]); one stored in its row is compressed
/// (`body text COMPRESSION lz4`). Either way the time-ordered UUIDs it names
/// compress by a few bytes more or less from run to run, and the int4-aligned
/// columns after it move in 4-byte steps with it, so a WAL figure that kept
/// the body would hold no fixed value (#7281, #7324, #7441).
pub(super) async fn inline_bodies(
    pool: &PgPool,
    from: jiff_sqlx::Timestamp,
    to: Option<jiff_sqlx::Timestamp>,
) -> u64 {
    let mut bytes = 0;
    for table in ["clinical.version", "party.version"] {
        bytes += body_span(pool, table, from, to).await;
    }
    bytes
}

/// The scratch tables [`body_span`] copies the rows into: as stored, and with
/// the body null.
const SCRATCH: [&str; 2] = ["statement_budget_body_stored", "statement_budget_body_bare"];

/// The bytes the bodies of `table`'s rows committed from `from` (until `to`)
/// take in their heap insert records, padding included: the records of the
/// rows copied as stored into a scratch table of the same layout, less those
/// of the same rows copied with the body null into another.
///
/// `pg_get_wal_block_info` gives each record's `record_length`, the figure
/// [`by_relation`] sums, so the difference follows the record's tuple bytes,
/// which a datum measure (`pg_column_size`) does not: it sees neither the
/// tuple's alignment nor its null bitmap. A compressed inline body is copied
/// as it is stored.
async fn body_span(
    pool: &PgPool,
    table: &str,
    from: jiff_sqlx::Timestamp,
    to: Option<jiff_sqlx::Timestamp>,
) -> u64 {
    let columns: String = sqlx::query_scalar(
        "SELECT /* statement_budget_own */ string_agg(quote_ident(attname), ', ' ORDER BY attnum) \
           FROM pg_attribute \
          WHERE attrelid = $1::regclass AND attnum > 0 AND NOT attisdropped \
            AND attgenerated = '' AND attname <> 'body'",
    )
    .bind(table)
    .fetch_one(pool)
    .await
    .expect("the version table's columns read");
    for name in SCRATCH {
        own(
            pool,
            &format!(
                "DROP TABLE IF EXISTS {name}; CREATE TABLE {name} (LIKE {table} \
                 INCLUDING COMPRESSION INCLUDING STORAGE INCLUDING GENERATED)"
            ),
        )
        .await;
    }
    let keeper = Keeper::hold(pool).await;
    let start = insert_lsn(pool).await;
    let mut copied = 0;
    for (name, body) in SCRATCH.into_iter().zip([", body", ""]) {
        copied += sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT /* statement_budget_own */ INTO {name} ({columns}{body}) \
             SELECT {columns}{body} FROM {table} \
              WHERE committed_at >= $1 AND ($2::timestamptz IS NULL OR committed_at < $2) \
                AND body IS NOT NULL AND pg_column_toast_chunk_id(body) IS NULL"
        )))
        .bind(from)
        .bind(to)
        .execute(pool)
        .await
        .expect("the rows copy into the scratch table")
        .rows_affected();
    }
    let bytes = if copied == 0 {
        // pg_walinspect refuses a range that holds no record (`XX000`), and a copy
        // of no row writes none.
        0
    } else {
        inserted_less_bare(pool, &start).await
    };
    keeper.release().await;
    own(pool, &format!("DROP TABLE {}, {}", SCRATCH[0], SCRATCH[1])).await;
    u64::try_from(bytes).expect("a body adds bytes to its row")
}

/// The heap insert records' bytes from `start` on into the first of
/// [`SCRATCH`], less those into the second.
async fn inserted_less_bare(pool: &PgPool, start: &str) -> i64 {
    let end = insert_lsn(pool).await;
    flushed(pool, &end).await;
    sqlx::query_scalar(
        "SELECT /* statement_budget_own */ coalesce(sum(CASE \
                  WHEN relfilenode = pg_relation_filenode($3::regclass) THEN record_length \
                  ELSE -record_length END), 0)::bigint \
           FROM (SELECT DISTINCT ON (start_lsn) start_lsn, relfilenode, record_length \
                   FROM pg_get_wal_block_info($1::pg_lsn, $2::pg_lsn, false) \
                  WHERE reldatabase = (SELECT oid FROM pg_database WHERE datname = current_database()) \
                    AND relfilenode IN (pg_relation_filenode($3::regclass), \
                                        pg_relation_filenode($4::regclass)) \
                    AND resource_manager = 'Heap' \
                    AND split_part(record_type, '+', 1) = 'INSERT') r",
    )
    .bind(start)
    .bind(&end)
    .bind(SCRATCH[0])
    .bind(SCRATCH[1])
    .fetch_one(pool)
    .await
    .expect("pg_walinspect reads the scratch inserts")
}

/// Runs the test's own `statements` on the server.
async fn own(pool: &PgPool, statements: &str) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "/* statement_budget_own */ {statements}"
    )))
    .execute(pool)
    .await
    .expect("the scratch table statement runs");
}

/// Waits until the server has flushed its WAL past `to`, which
/// `pg_walinspect` reads only once flushed.
///
/// The servers commit asynchronously, and their WAL writer flushes the last
/// partial page only up to the newest asynchronous commit
/// (`XLogBackgroundFlush`, PostgreSQL 18 `xlog.c`), so WAL past the last
/// commit waits for another one. On a quiet server none may come (#7514), so
/// the wait commits one transaction of its own after `to`, synchronously,
/// which flushes the WAL through it.
pub(super) async fn flushed(pool: &PgPool, to: &str) {
    sqlx::query_scalar::<_, String>(
        "SELECT /* statement_budget_own */ \
                set_config('synchronous_commit', 'on', true) || pg_current_xact_id()::text",
    )
    .fetch_one(pool)
    .await
    .expect("the flushing commit runs");
    for _ in 0..400 {
        let past: bool = sqlx::query_scalar(
            "SELECT /* statement_budget_own */ pg_current_wal_flush_lsn() >= $1::pg_lsn",
        )
        .bind(to)
        .fetch_one(pool)
        .await
        .expect("the flush position reads");
        if past {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the server did not flush its write-ahead log");
}

/// The blocks of `pg_get_wal_block_info` between `$1` and `$2`, each with
/// the data of its record's next block (`next_data`) and its record's count
/// of blocks (`blocks`), which [`LEAF_SPLIT`] reads a split by.
const BLOCKS: &str = "(SELECT *, lead(block_data) OVER (PARTITION BY start_lsn ORDER BY block_id) \
                              AS next_data, \
                              count(*) OVER (PARTITION BY start_lsn) AS blocks \
                         FROM pg_get_wal_block_info($1::pg_lsn, $2::pg_lsn))";

/// A B-tree insert into a posting list counts two bytes less (#7757).
///
/// An insert whose heap TID falls inside a posting list of an equal key
/// writes `INSERT_POST`, the leaf insert's record and the two bytes of its
/// `postingoff` (PostgreSQL 18 `nbtinsert.c`, `_bt_insertonpg`); whether it
/// does depends on where the heap had room, so on what vacuum freed.
const POSTING_INSERT: &str =
    "WHEN w.resource_manager = 'Btree' AND w.record_type = 'INSERT_POST' THEN -2";

/// A leaf split counts as the leaf insert of its new item (#7757).
///
/// An insert into a full leaf page writes no leaf insert: the split that
/// makes room carries the new item (`nbtinsert.c`, `_bt_split`), and which
/// insert meets a full page depends on where the earlier keys fell. A leaf
/// insert writes 48 bytes around its item: the record header, the block
/// reference, the main data's header and the item's offset. The item is
/// logged on the left page for `SPLIT_L` or with a posting split; else it is
/// among the right page's items, which the record holds last added first,
/// behind the right page's high key unless the page was the rightmost (the
/// record then names no third block).
const LEAF_SPLIT: &str = "WHEN w.resource_manager = 'Btree' AND w.block_id = 0 \
            AND w.record_type IN ('SPLIT_L', 'SPLIT_R') AND w.description LIKE 'level: 0,%' THEN \
         (SELECT 48 - w.record_length + CASE \
                   WHEN w.record_type = 'SPLIT_L' OR s.posting <> 0 \
                   THEN (get_byte(w.block_data, 6) + 256 * get_byte(w.block_data, 7)) & 8191 \
                   ELSE (WITH RECURSIVE item (pos, n) AS ( \
                             SELECT 0, 0 \
                           UNION ALL \
                             SELECT pos + ((((get_byte(w.next_data, pos + 6) \
                                              + 256 * get_byte(w.next_data, pos + 7)) & 8191) \
                                            + 7) / 8) * 8, n + 1 \
                               FROM item \
                              WHERE pos < length(w.next_data) \
                                AND ((get_byte(w.next_data, pos + 6) \
                                      + 256 * get_byte(w.next_data, pos + 7)) & 8191) > 0) \
                         SELECT (get_byte(w.next_data, pos + 6) \
                                 + 256 * get_byte(w.next_data, pos + 7)) & 8191 \
                           FROM item \
                          WHERE n = (SELECT max(n) FROM item) - 1 \
                                    - (CASE WHEN w.blocks > 2 THEN 1 ELSE 0 END \
                                       + s.newitem - s.firstright)) \
                   END \
            FROM (SELECT substring(w.description FROM 'firstrightoff: ([0-9]+)')::int \
                           AS firstright, \
                         substring(w.description FROM 'newitemoff: ([0-9]+)')::int AS newitem, \
                         substring(w.description FROM 'postingoff: ([0-9]+)')::int AS posting) s)";

/// An update that stays on its page counts its shared bytes back (#7757).
///
/// Such an update logs only the bytes of the new row that differ from the
/// old one, with the length of the shared prefix and suffix in two bytes
/// each (`heapam.c`, `log_heap_update`, flags 0x20 and 0x40); how many bytes
/// two transaction ids or two instants share differs from run to run. The
/// lengths read little-endian, as the CI runners store them.
const SAME_PAGE_UPDATE: &str = "WHEN w.resource_manager = 'Heap' AND w.block_id = 0 \
            AND split_part(w.record_type, '+', 1) IN ('UPDATE', 'HOT_UPDATE') THEN \
         (SELECT CASE WHEN f & 32 <> 0 \
                      THEN get_byte(w.block_data, 0) + 256 * get_byte(w.block_data, 1) - 2 \
                      ELSE 0 END \
               + CASE WHEN f & 64 <> 0 \
                      THEN get_byte(w.block_data, (f & 32) / 16) \
                           + 256 * get_byte(w.block_data, (f & 32) / 16 + 1) - 2 \
                      ELSE 0 END \
            FROM (SELECT coalesce(('x' || lpad(substring(w.description \
                    FROM 'flags: 0x([0-9A-Fa-f]+)'), 8, '0'))::bit(32)::int, 0) AS f) u)";

/// The length of a row record of [`BLOCKS`], as `w`, that does not depend
/// on the page the row lands on (#7757): [`POSTING_INSERT`], [`LEAF_SPLIT`]
/// and [`SAME_PAGE_UPDATE`].
fn stable_length() -> String {
    format!("w.record_length + CASE {POSTING_INSERT} {LEAF_SPLIT} {SAME_PAGE_UPDATE} ELSE 0 END")
}

/// The records of the test's database between `from` and `to`, outside
/// the system catalogs, by resource manager and kind, with the difference
/// [`stable_length`] makes to their bytes: where a window's row records
/// went page by page (#7757).
pub(super) async fn record_kinds(pool: &PgPool, from: &str, to: &str) -> String {
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT /* statement_budget_own */ w.resource_manager || ' ' \
                || split_part(w.record_type, '+', 1), count(*), \
                sum({stable} - w.record_length)::bigint \
           FROM (SELECT DISTINCT ON (start_lsn) * \
                   FROM {BLOCKS} b \
                  ORDER BY start_lsn, block_id) w \
           JOIN pg_class c ON pg_relation_filenode(c.oid) = w.relfilenode \
          WHERE w.reldatabase = (SELECT oid FROM pg_database WHERE datname = current_database()) \
            AND c.relnamespace NOT IN \
                ('pg_catalog'::regnamespace, 'information_schema'::regnamespace) \
          GROUP BY 1 ORDER BY 1",
        stable = stable_length(),
    )))
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .expect("pg_walinspect reads the record kinds");
    let vacuums: i64 = sqlx::query_scalar(
        "SELECT /* statement_budget_own */ coalesce(sum(autovacuum_count + vacuum_count), 0)::bigint \
           FROM pg_stat_user_tables",
    )
    .fetch_one(pool)
    .await
    .expect("the vacuum counts read");
    let kinds: Vec<String> = rows
        .into_iter()
        .map(|(kind, records, restored)| {
            if restored == 0 {
                format!("{kind} {records}")
            } else {
                format!("{kind} {records} ({restored:+} B)")
            }
        })
        .collect();
    format!(
        "  record kinds ({vacuums} vacuums of the database's tables so far): {}",
        kinds.join(", ")
    )
}

/// The row records between `from` and `to` that touch a relation of the
/// test's database outside the system catalogs, by relation: name, record
/// bytes and records.
///
/// A record counts when it names a table, index or TOAST table of a schema
/// of the server's in this database, so autovacuum's catalog rows, the shared
/// catalogs and other databases are left out; the index of `pg_statistic`'s
/// TOAST table is a catalog relation too (#6035). Only the per-row records
/// count: a heap insert, update, delete or lock, a B-tree leaf insert or
/// split and a GIN pending-list insert, each at its [`stable_length`],
/// whatever the page it lands on (#7757); other page maintenance falls on
/// whichever row crosses a page boundary first, which moves between runs.
pub(super) async fn by_relation(pool: &PgPool, from: &str, to: &str) -> Vec<(String, u64, u64)> {
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT /* statement_budget_own */ c.relname, \
                sum(b.record_length)::bigint, count(*) \
           FROM (SELECT DISTINCT ON (start_lsn, relfilenode) start_lsn, relfilenode, \
                        {stable} AS record_length \
                   FROM {BLOCKS} w \
                  WHERE reldatabase = (SELECT oid FROM pg_database WHERE datname = current_database()) \
                    AND ((resource_manager = 'Heap' \
                          AND split_part(record_type, '+', 1) \
                              IN ('INSERT', 'UPDATE', 'HOT_UPDATE', 'DELETE', 'LOCK')) \
                      OR (resource_manager = 'Heap2' AND record_type LIKE 'MULTI_INSERT%') \
                      OR (resource_manager = 'Btree' AND record_type IN ('INSERT_LEAF', 'INSERT_POST')) \
                      OR (resource_manager = 'Btree' AND record_type IN ('SPLIT_L', 'SPLIT_R') \
                          AND description LIKE 'level: 0,%') \
                      OR (resource_manager = 'Gin' AND record_type = 'UPDATE_META_PAGE')) \
                  ORDER BY start_lsn, relfilenode, block_id) b \
           JOIN pg_class c ON pg_relation_filenode(c.oid) = b.relfilenode \
           LEFT JOIN pg_index i ON i.indexrelid = c.oid \
           LEFT JOIN pg_class owner ON owner.reltoastrelid = coalesce(i.indrelid, c.oid) \
          WHERE coalesce(owner.relnamespace, c.relnamespace) NOT IN \
                ('pg_catalog'::regnamespace, 'information_schema'::regnamespace) \
          GROUP BY 1 ORDER BY 2 DESC, 1",
        stable = stable_length(),
    )))
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .expect("pg_walinspect reads");
    rows.into_iter()
        .map(|(name, bytes, records)| {
            (
                name,
                u64::try_from(bytes).expect("a count"),
                u64::try_from(records).expect("a count"),
            )
        })
        .collect()
}

/// The rows of `table` that `filter` picks for the window from `$1` until
/// `$2`, each by `key`, with the stored size of each of its columns and the
/// compression of each compressed one: where a row's length moved between
/// two requests that wrote the same document (#7848).
pub(super) async fn column_sizes(
    pool: &PgPool,
    table: &str,
    key: &str,
    filter: &str,
    from: jiff_sqlx::Timestamp,
    to: jiff_sqlx::Timestamp,
) -> std::collections::BTreeMap<String, String> {
    let sizes: String = sqlx::query_scalar(
        "SELECT /* statement_budget_own */ string_agg(format( \
                  '%L || ''='' || coalesce(pg_column_size(t.%I)::text, ''null'') \
                   || coalesce('':'' || pg_column_compression(t.%I), '''')', \
                  attname, attname, attname), ' || '' '' || ' ORDER BY attnum) \
           FROM pg_attribute \
          WHERE attrelid = $1::regclass AND attnum > 0 AND NOT attisdropped",
    )
    .bind(table)
    .fetch_one(pool)
    .await
    .expect("the table's columns read");
    let rows: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT /* statement_budget_own */ {key}, {sizes} FROM {table} t WHERE {filter}"
    )))
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .expect("the window's rows read");
    rows.into_iter().collect()
}

/// The heap records of `relation` between `from` and `to` in the order they
/// were written, each with its kind, length and page image: the row, by its
/// place, whose record moved when no column of it did (#7848).
pub(super) async fn heap_records(
    pool: &PgPool,
    relation: &str,
    from: &str,
    to: &str,
) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT /* statement_budget_own */ format('%s %s B, image %s B %s, row data %s B', \
                split_part(record_type, '+', 1), record_length, block_fpi_length, \
                coalesce(block_fpi_info::text, '{}'), block_data_length) \
           FROM pg_get_wal_block_info($1::pg_lsn, $2::pg_lsn) \
          WHERE resource_manager = 'Heap' \
            AND relfilenode = pg_relation_filenode($3::regclass) \
            AND reldatabase = (SELECT oid FROM pg_database WHERE datname = current_database()) \
          ORDER BY start_lsn, block_id",
    )
    .bind(from)
    .bind(to)
    .bind(relation)
    .fetch_all(pool)
    .await
    .expect("pg_walinspect reads the relation's records")
}

/// Whether `relation` holds what an entry costs once: the entry, its hold,
/// the shared parts, their indexes and sequences.
fn entry_relation(relation: &str) -> bool {
    !pass_relation(relation)
        && [
            "access_log_",
            "ix_access_log_",
            "pk_access_log_",
            "uq_access_log_",
        ]
        .iter()
        .any(|prefix| relation.starts_with(prefix))
}

/// Whether `relation` is the sealer's or the frontier's, written about once a
/// minute and once a second whatever the entries: the seals and the delivery
/// frontier.
pub(super) fn pass_relation(relation: &str) -> bool {
    relation.starts_with("access_log_seal")
        || relation.starts_with("pk_access_log_seal")
        || relation.starts_with("uq_access_log_seal")
        || relation.starts_with("delivery_frontier")
        || relation.starts_with("pk_delivery_frontier")
        || relation.starts_with("audit_event_seal")
        || relation.starts_with("pk_audit_event_seal")
        || relation.starts_with("uq_audit_event_seal")
}

/// Each kind of request's entries cost the access log at most their per-entry
/// ceiling in [`CEILINGS`].
#[tokio::test]
async fn an_access_log_entry_stays_within_its_wal_ceiling() {
    // The budgets count what a release build does, without the debug reference cells.
    ferroehr::aql::sql::without_reference_cells();
    let (_db, pool, _svc, app) = Box::pin(super::served()).await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_walinspect")
        .execute(&pool)
        .await
        .expect("pg_walinspect: a contrib module the server ships");
    kept(&pool).await;
    let full_pages: String = sqlx::query_scalar("SELECT current_setting('full_page_writes')")
        .fetch_one(&pool)
        .await
        .expect("full_page_writes reads");
    assert_eq!(
        full_pages, "off",
        "the count is of the records alone, as on the testkit and CI servers"
    );
    let mut made = Vec::new();
    for _ in 0..EHRS {
        made.push(ehr_with_composition(&app).await);
    }
    let mut report = String::new();
    let mut over = false;
    for (kind, entry_ceiling) in CEILINGS {
        for (ehr, vo) in &made {
            kind.send(&app, ehr, vo).await;
        }
        drained(&pool).await;
        let before = entries(&pool).await;
        let window = Window::sent(&pool, &app, kind, &made).await;
        let written = entries(&pool).await - before;
        assert!(written > 0, "{}: the requests write entries", kind.name());
        let relations = by_relation(&pool, &window.from, &window.to).await;
        window.close().await;
        let bytes_of = |of: fn(&str) -> bool| -> u64 {
            relations
                .iter()
                .filter(|(name, ..)| of(name))
                .map(|(_, bytes, _)| bytes)
                .sum()
        };
        let per_entry = bytes_of(entry_relation).div_euclid(written);
        writeln!(
            report,
            "{}: {written} entries over {REQUESTS} requests: {per_entry} B per entry \
             (ceiling {entry_ceiling}), {} B of the sealer's and the frontier's rows",
            kind.name(),
            bytes_of(pass_relation),
        )
        .expect("a String takes the report");
        for (name, bytes, records) in relations
            .iter()
            .filter(|(name, ..)| entry_relation(name) || pass_relation(name))
        {
            writeln!(report, "  {bytes:>9} B {records:>5} records  {name}")
                .expect("a String takes the line");
        }
        over |= per_entry > entry_ceiling;
    }
    eprintln!("{report}");
    assert!(
        !over,
        "the access log exceeds a write-ahead log ceiling:\n{report}"
    );
}

/// The compositions measured: the IPS of 402 node rows, and the gate's lab
/// result of a few dozen.
#[derive(Clone, Copy)]
enum Fixture {
    /// The vendored IPS composition the harness's template validates.
    Ips,
    /// The CKM generic laboratory test result example.
    Lab,
}

impl Fixture {
    fn name(self) -> &'static str {
        match self {
            Self::Ips => "IPS commit",
            Self::Lab => "lab commit",
        }
    }

    fn body(self) -> String {
        match self {
            Self::Ips => crate::common::ips_canonical_composition().to_string(),
            Self::Lab => corpus("generic-lab-test-result.example.json"),
        }
    }
}

/// A file of the shared corpus's CKM templates.
fn corpus(file: &str) -> String {
    std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/templates/ckm")
            .join(file),
    )
    .expect("the CKM corpus file is vendored")
}

/// The most write-ahead log one composition commit may write, in bytes of
/// row records over the relations of the commit (everything but the access
/// log's and the audit intake's) less its stored body ([`inline_bodies`],
/// #7328), and the most statements `PostgreSQL` may
/// run nested in it that name a clinical relation (foreign-key checks and
/// triggers), by fixture (#6393).
// NOTE: owner decision of 2026-12-08 (#7331), the measured maximum on the isolated cluster
// (IPS 161761, lab 7549 over eight runs, lab once 7542) plus the suite's 16-byte WAL margin.
const COMMIT_CEILINGS: [(Fixture, u64, u64); 2] =
    [(Fixture::Ips, 161_777, 8), (Fixture::Lab, 7565, 8)];

/// Whether `relation` is written by a commit rather than by the access log or
/// the audit intake beside it.
pub(super) fn commit_relation(relation: &str) -> bool {
    ["commit_audit", "pk_commit_audit", "uq_commit_audit"]
        .iter()
        .any(|prefix| relation.starts_with(prefix))
        || !entry_relation(relation) && !pass_relation(relation) && !relation.contains("audit_")
}

/// Each composition commit writes at most its ceiling in [`COMMIT_CEILINGS`]
/// of write-ahead log and runs at most its nested statements (#5969). Whether
/// a full B-tree leaf page splits or is cleared first depends on the oldest
/// snapshot of the whole cluster, so the test runs on the isolated cluster,
/// where no other test's transaction holds one (#7331).
#[tokio::test]
async fn a_composition_commit_stays_within_its_wal_ceiling() {
    // The budgets count what a release build does, without the debug reference cells.
    ferroehr::aql::sql::without_reference_cells();
    let (_db, pool, _svc, app) = Box::pin(super::served_alone()).await;
    let made = commit_fixture(&app, &pool).await;
    let mut report = String::new();
    let mut over = false;
    for (fixture, ceiling, nested_ceiling) in COMMIT_CEILINGS {
        let body = fixture.body();
        let commit = |ehr: String| {
            let body = body.clone();
            let app = app.clone();
            async move {
                let (status, answer) = send(
                    &app,
                    "POST",
                    &format!("{BASE}/ehr/{ehr}/composition"),
                    "root",
                    None,
                    Some(("application/json", body)),
                )
                .await;
                assert_eq!(status, StatusCode::CREATED, "{}: {answer}", fixture.name());
            }
        };
        for (ehr, _) in &made {
            commit(ehr.clone()).await;
        }
        let since = now(&pool).await;
        let (relations, evicted, kinds) = commit_window(&pool, async {
            for (_, (ehr, _)) in (0..REQUESTS).zip(made.iter().cycle()) {
                commit(ehr.clone()).await;
            }
        })
        .await;
        let bodies = inline_bodies(&pool, since, None).await;
        let commits: u64 = relations
            .iter()
            .filter(|(name, ..)| commit_relation(name) && !toast_relation(name))
            .map(|(_, bytes, _)| bytes)
            .sum::<u64>()
            .saturating_sub(bodies);
        let per_commit = commits.div_euclid(REQUESTS);
        let nested = nested_calls(&pool).await.div_euclid(REQUESTS);
        testkit::statements::assert_statements_kept(&pool, evicted)
            .await
            .expect("no statement evicted while the test counted them");
        writeln!(
            report,
            "{}: {REQUESTS} commits wrote {commits} bytes of row records, {per_commit} per \
             commit (ceiling {ceiling}), {bodies} B of bodies stored in their rows and every \
             TOAST table left out; {nested} nested statements per commit (ceiling \
             {nested_ceiling})",
            fixture.name(),
        )
        .expect("a String takes the report");
        for (name, bytes, records) in relations
            .iter()
            .filter(|(name, ..)| commit_relation(name))
            .take(12)
        {
            writeln!(report, "  {bytes:>9} B {records:>6} records  {name}")
                .expect("a String takes the line");
        }
        writeln!(report, "{kinds}").expect("a String takes the kinds");
        over |= per_commit > ceiling || nested > nested_ceiling;
    }
    eprintln!("{report}");
    assert!(
        !over,
        "a commit exceeds its write-ahead log or nested-statement ceiling:\n{report}"
    );
}

/// Loads the measuring extensions, uploads the lab template and makes the
/// [`EHRS`] EHRs the commits go to, each with a composition.
async fn commit_fixture(app: &Router, pool: &PgPool) -> Vec<(String, String)> {
    for extension in ["pg_stat_statements", "pg_walinspect"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE EXTENSION IF NOT EXISTS {extension}"
        )))
        .execute(pool)
        .await
        .expect("the server loads the extension");
    }
    kept(pool).await;
    let (status, body) = send(
        app,
        "POST",
        &format!("{BASE}/definition/template/adl1.4"),
        "root",
        None,
        Some(("application/xml", corpus("generic-lab-test-result.opt"))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "lab OPT upload: {body}");
    let mut made = Vec::new();
    for _ in 0..EHRS {
        made.push(ehr_with_composition(app).await);
    }
    made
}

/// The write-ahead log by relation that `commits` writes, with the
/// statement counts reset before it and a temporary slot keeping the
/// window's WAL, the statement table's evictions when the count began, and
/// the window's [`record_kinds`].
pub(super) async fn commit_window(
    pool: &PgPool,
    commits: impl Future<Output = ()>,
) -> (Vec<(String, u64, u64)>, i64, String) {
    drained(pool).await;
    let evicted = testkit::statements::statement_window(pool)
        .await
        .expect("the statement counts reset");
    let keeper = Keeper::hold(pool).await;
    let from = insert_lsn(pool).await;
    commits.await;
    drained(pool).await;
    let to = insert_lsn(pool).await;
    flushed(pool, &to).await;
    let relations = by_relation(pool, &from, &to).await;
    let kinds = record_kinds(pool, &from, &to).await;
    keeper.release().await;
    (relations, evicted, kinds)
}

/// The calls of the statements `PostgreSQL` ran nested in the test's
/// database's statements since the last reset that name a clinical relation:
/// the foreign-key checks and triggers of a commit, and none of the audit
/// schema's intake, release and chainer statements.
async fn nested_calls(pool: &PgPool) -> u64 {
    let calls: i64 = sqlx::query_scalar(
        "SELECT /* statement_budget_own */ coalesce(sum(calls), 0)::bigint \
         FROM pg_stat_statements \
         WHERE NOT toplevel AND dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND query LIKE '%\"clinical\".%'",
    )
    .fetch_one(pool)
    .await
    .expect("pg_stat_statements reads");
    u64::try_from(calls).expect("a count")
}
