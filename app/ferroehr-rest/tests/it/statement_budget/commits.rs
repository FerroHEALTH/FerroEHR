// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The transactions a read commits (#7105): each `COMMIT` record the WAL holds
//! between a window's two positions, attributed by its transaction id to the
//! relations of the test's database its records touch, read with
//! `pg_walinspect`. A read writes its access-log entry and nothing else, so
//! each of its commits is an entry's or a background round's, and none
//! commits clinical rows or commits without a row. No openEHR spec governs
//! how a read is executed: our own design.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use sqlx::PgPool;

use super::wal::{Kind, REQUESTS, Window, kept, pass_relation};
use super::{EHRS, drained, entries};
use crate::access_evaluator_http::ehr_with_composition;

/// The reads measured.
const READS: [Kind; 3] = [Kind::Read, Kind::Single, Kind::Population];

/// What one committed transaction wrote.
#[derive(Default)]
struct Committed {
    /// The relations of the test's database its records touch.
    relations: Vec<String>,
    /// Whether a record of it touches a relation of another database.
    elsewhere: bool,
}

/// Where a committed transaction belongs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Owner {
    /// It wrote access-log entries: the request's own record.
    Entry,
    /// It wrote only a background round's rows (the sealer's, the
    /// frontier's) or the release of a hold.
    Background,
    /// It wrote a relation of the test's database outside the access log: a
    /// read writing data.
    Clinical,
    /// It wrote no row anywhere: a transaction id taken for nothing.
    Empty,
    /// It wrote only another database's rows: another test's.
    Elsewhere,
}

impl Committed {
    fn owner(&self) -> Owner {
        if self.relations.iter().any(|r| entry_row(r)) {
            Owner::Entry
        } else if self
            .relations
            .iter()
            .any(|r| !pass_relation(r) && !hold_row(r))
        {
            Owner::Clinical
        } else if !self.relations.is_empty() {
            Owner::Background
        } else if self.elsewhere {
            Owner::Elsewhere
        } else {
            Owner::Empty
        }
    }
}

/// Whether `relation` is an access record's own table, index or shared
/// part: an access-log entry's, or a system record's.
fn entry_row(relation: &str) -> bool {
    !pass_relation(relation)
        && !hold_row(relation)
        && [
            "access_log_",
            "ix_access_log_",
            "pk_access_log_",
            "uq_access_log_",
            "audit_event",
            "ix_audit_event",
            "pk_audit_event",
            "uq_audit_event",
        ]
        .iter()
        .any(|prefix| relation.starts_with(prefix))
}

/// Whether `relation` holds the reservations of a write's entry, which the
/// chainer round releases.
fn hold_row(relation: &str) -> bool {
    ["access_log_hold", "audit_event_hold", "audit_reservation"]
        .iter()
        .any(|hold| relation.contains(hold))
}

/// Each transaction id committed between `from` and `to`, with what it
/// wrote.
async fn committed(pool: &PgPool, from: &str, to: &str) -> BTreeMap<i64, Committed> {
    let rows: Vec<(i64, Option<String>, bool)> = sqlx::query_as(
        "WITH c AS (SELECT DISTINCT xid FROM pg_get_wal_records_info($1::pg_lsn, $2::pg_lsn) \
                     WHERE resource_manager = 'Transaction' AND record_type LIKE 'COMMIT%' \
                       AND xid::text <> '0'), \
              b AS (SELECT DISTINCT xid, reldatabase, relfilenode \
                      FROM pg_get_wal_block_info($1::pg_lsn, $2::pg_lsn)) \
         SELECT /* statement_budget_own */ c.xid::text::bigint, cl.relname, \
                coalesce(b.reldatabase <> (SELECT oid FROM pg_database \
                                            WHERE datname = current_database()), false) \
           FROM c \
           LEFT JOIN b ON b.xid = c.xid \
           LEFT JOIN pg_class cl ON b.reldatabase = (SELECT oid FROM pg_database \
                                                      WHERE datname = current_database()) \
                                AND pg_relation_filenode(cl.oid) = b.relfilenode",
    )
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .expect("pg_walinspect reads");
    let mut by_xid: BTreeMap<i64, Committed> = BTreeMap::new();
    for (xid, relation, elsewhere) in rows {
        let committed = by_xid.entry(xid).or_default();
        committed.elsewhere |= elsewhere;
        if let Some(relation) = relation
            && !committed.relations.contains(&relation)
        {
            committed.relations.push(relation);
        }
    }
    by_xid
}

/// A read commits only its access-log entries: no transaction of a read
/// window writes a relation outside the access log, and the windows hold
/// fewer transactions that wrote no row at all than half their requests, so
/// no read takes a transaction id for nothing (another test's on the shared
/// server may fall in a window).
#[tokio::test]
async fn a_read_commits_only_its_access_log_entries() {
    ferroehr::aql::sql::without_reference_cells();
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
             {} clinical, {} empty, {} another database's",
            kind.name(),
            count(Owner::Entry),
            count(Owner::Background),
            count(Owner::Clinical),
            count(Owner::Empty),
            count(Owner::Elsewhere),
        )
        .expect("a String takes the report");
        for (xid, committed) in &by_xid {
            let owner = committed.owner();
            if owner != Owner::Elsewhere {
                writeln!(
                    report,
                    "  xid {xid} {owner:?}: {}",
                    committed.relations.join(", ")
                )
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
