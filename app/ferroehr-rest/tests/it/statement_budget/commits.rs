// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The transactions a read commits (#7105): each `COMMIT` record the WAL holds
//! between a window's two positions, attributed by its transaction id to the
//! tables of the test's database its records touch (an index or TOAST record
//! counts for its table), read with `pg_walinspect`. A read writes its access
//! record and nothing else, so each of its commits writes an access record
//! table; the audit schema's other tables are its background rounds', the
//! system catalogs the server's own (autovacuum's statistics), and every
//! other schema's a read writing data. Autovacuum's ANALYZE also moves the
//! pending list of a table's GIN indexes (PostgreSQL docs, GIN Fast Update
//! Technique), in the transaction that writes the statistics. A commit that
//! wrote no row names no database in the WAL, so it is bounded, not
//! attributed. No openEHR spec governs how a read is executed: our own design.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use sqlx::PgPool;

use super::wal::{Kind, REQUESTS, Window, kept};
use super::{EHRS, drained, entries};
use crate::access_evaluator_http::ehr_with_composition;

/// The reads measured.
const READS: [Kind; 3] = [Kind::Read, Kind::Single, Kind::Population];

/// The tables of the audit schema an access record is written to: an
/// access-log entry with its shared part and the sequence of its key, and a
/// system record.
const RECORD_TABLES: [&str; 5] = [
    "access_log_entry",
    "access_log_entry_id_seq",
    "access_log_shared",
    "audit_event",
    "audit_event_id_seq",
];

/// The schema an access record is written to.
const AUDIT: &str = "audit";

/// The schemas of the server's own catalogs.
const CATALOGS: [&str; 3] = ["pg_catalog", "pg_toast", "information_schema"];

/// The catalog every ANALYZE writes and no read does.
const STATISTICS: (&str, &str) = ("pg_catalog", "pg_statistic");

/// One relation a committed transaction wrote.
#[derive(PartialEq, Eq)]
struct Written {
    schema: String,
    /// The table; an index or TOAST record counts for its table.
    table: String,
    /// Whether the record is one of a GIN index of the table.
    gin: bool,
}

/// What one committed transaction wrote.
#[derive(Default)]
struct Committed {
    /// The relations of the test's database its records touch.
    tables: Vec<Written>,
    /// Whether a record of it touches a relation of another database.
    elsewhere: bool,
}

/// Where a committed transaction belongs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Owner {
    /// It wrote an access record: the request's own.
    Entry,
    /// It wrote only the audit schema's other tables: a background round
    /// (the frontier's search copy, a seal, the release of a hold).
    Background,
    /// It wrote only the system catalogs, and beside statistics the GIN
    /// indexes of the analyzed table: the server's own work, autovacuum's.
    Server,
    /// It wrote a table outside the audit schema and the catalogs: a read
    /// writing data.
    Clinical,
    /// It wrote no row anywhere: a transaction id taken for nothing, by a
    /// read or by another database's session.
    Empty,
    /// It wrote only another database's rows: another test's.
    Elsewhere,
}

impl Committed {
    fn owner(&self) -> Owner {
        let audit = |w: &&Written| w.schema == AUDIT;
        let analyzed = self
            .tables
            .iter()
            .any(|w| (w.schema.as_str(), w.table.as_str()) == STATISTICS);
        let server = |w: &&Written| CATALOGS.contains(&w.schema.as_str()) || (analyzed && w.gin);
        if self
            .tables
            .iter()
            .filter(audit)
            .any(|w| RECORD_TABLES.contains(&w.table.as_str()))
        {
            Owner::Entry
        } else if self.tables.iter().any(|w| !audit(&w) && !server(&w)) {
            Owner::Clinical
        } else if self.tables.iter().any(|w| audit(&w)) {
            Owner::Background
        } else if !self.tables.is_empty() {
            Owner::Server
        } else if self.elsewhere {
            Owner::Elsewhere
        } else {
            Owner::Empty
        }
    }
}

/// A committed transaction id with one relation it wrote: its schema, its table,
/// whether it is another database's, and whether it is a GIN index.
type WalRow = (i64, Option<String>, Option<String>, bool, bool);

/// Each transaction id committed between `from` and `to`, with what it
/// wrote.
async fn committed(pool: &PgPool, from: &str, to: &str) -> BTreeMap<i64, Committed> {
    let rows: Vec<WalRow> = sqlx::query_as(
        "/* statement_budget_own */ WITH me AS (SELECT oid FROM pg_database WHERE datname = current_database()), \
              c AS (SELECT DISTINCT xid FROM pg_get_wal_records_info($1::pg_lsn, $2::pg_lsn) \
                     WHERE resource_manager = 'Transaction' AND record_type LIKE 'COMMIT%' \
                       AND xid::text <> '0'), \
              b AS (SELECT DISTINCT xid, reldatabase, relfilenode \
                      FROM pg_get_wal_block_info($1::pg_lsn, $2::pg_lsn)) \
         SELECT c.xid::text::bigint, \
                coalesce(toasted.relnamespace, base.relnamespace)::regnamespace::text, \
                coalesce(toasted.relname, base.relname), \
                coalesce(b.reldatabase NOT IN (SELECT oid FROM me), false), \
                coalesce(am.amname = 'gin', false) \
           FROM c \
           LEFT JOIN b ON b.xid = c.xid \
           LEFT JOIN pg_class cl ON b.reldatabase IN (SELECT oid FROM me) \
                                AND pg_relation_filenode(cl.oid) = b.relfilenode \
           LEFT JOIN pg_am am ON am.oid = cl.relam \
           LEFT JOIN pg_index i ON i.indexrelid = cl.oid \
           LEFT JOIN pg_class base ON base.oid = coalesce(i.indrelid, cl.oid) \
           LEFT JOIN pg_class toasted ON toasted.reltoastrelid = base.oid",
    )
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .expect("pg_walinspect reads");
    let mut by_xid: BTreeMap<i64, Committed> = BTreeMap::new();
    for (xid, schema, table, elsewhere, gin) in rows {
        let committed = by_xid.entry(xid).or_default();
        committed.elsewhere |= elsewhere;
        if let (Some(schema), Some(table)) = (schema, table) {
            let written = Written { schema, table, gin };
            if !committed.tables.contains(&written) {
                committed.tables.push(written);
            }
        }
    }
    by_xid
}

/// A read commits only its access records: no transaction of a read window
/// writes a table outside the audit schema and the system catalogs (but for
/// the GIN pending lists autovacuum moves as it analyzes), and the
/// windows hold fewer transactions that wrote no row at all than half their
/// requests, so no read takes a transaction id for nothing. Such a commit
/// names no database, so the test runs on the isolated cluster, where no other
/// test's session commits one (#7198).
#[tokio::test]
async fn a_read_commits_only_its_access_log_entries() {
    ferroehr::aql::sql::without_reference_cells();
    let (_db, pool, _svc, app) = Box::pin(super::served_alone()).await;
    sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_walinspect")
        .execute(&pool)
        .await
        .expect("pg_walinspect: a contrib module the server ships");
    kept(&pool).await;
    let mut made = Vec::new();
    for _ in 0..EHRS {
        made.push(ehr_with_composition(&app).await);
    }
    let mut report = String::new();
    let mut wrong = Vec::new();
    for kind in READS {
        for (ehr, vo) in &made {
            kind.send(&app, ehr, vo).await;
        }
        drained(&pool).await;
        let before = entries(&pool).await;
        let window = Window::sent(&pool, &app, kind, &made).await;
        let written = entries(&pool).await - before;
        let by_xid = committed(&pool, &window.from, &window.to).await;
        window.close().await;
        let mut owners: BTreeMap<Owner, u64> = BTreeMap::new();
        for committed in by_xid.values() {
            *owners.entry(committed.owner()).or_default() += 1;
        }
        let count = |owner: Owner| owners.get(&owner).copied().unwrap_or(0);
        writeln!(
            report,
            "{}: {REQUESTS} requests, {written} entries, commits: {} entry, {} background, \
             {} server, {} clinical, {} empty, {} another database's",
            kind.name(),
            count(Owner::Entry),
            count(Owner::Background),
            count(Owner::Server),
            count(Owner::Clinical),
            count(Owner::Empty),
            count(Owner::Elsewhere),
        )
        .expect("a String takes the report");
        for (xid, committed) in &by_xid {
            let owner = committed.owner();
            if owner != Owner::Elsewhere {
                let tables: Vec<String> = committed
                    .tables
                    .iter()
                    .map(|w| {
                        let index = if w.gin { " (GIN index)" } else { "" };
                        format!("{}.{}{index}", w.schema, w.table)
                    })
                    .collect();
                writeln!(report, "  xid {xid} {owner:?}: {}", tables.join(", "))
                    .expect("a String takes the line");
            }
        }
        if count(Owner::Clinical) > 0 || count(Owner::Empty) * 2 >= REQUESTS {
            wrong.push(kind.name());
        }
        assert!(
            count(Owner::Entry) <= written,
            "{}: more entry commits than entries\n{report}",
            kind.name()
        );
    }
    eprintln!("{report}");
    assert!(
        wrong.is_empty(),
        "a read commits more than its access-log entries: {wrong:?}\n{report}"
    );
}
