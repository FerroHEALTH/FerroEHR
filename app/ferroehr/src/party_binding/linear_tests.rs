// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the per-row cost tests of the party-binding statements share
//! (#7167): the two sizes, a `time_validity` of the generated RM types, the
//! CPU time a statement takes in its backend, the measure of the two sizes in
//! turn and the bound on the cost per row. No openEHR spec governs the side
//! tables or their SQL: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the `time_validity` fragments the \
              side-table rows are derived from"
)]

use std::time::Duration;

use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use serde_json::Value;

/// The rows of the small write.
pub(crate) const SMALL: u32 = 2048;

/// The rows of the large write.
pub(crate) const LARGE: u32 = 32768;

/// The runs each size is timed over; the fastest of each counts.
const RUNS: usize = 3;

/// A `DV_INTERVAL<DV_DATE>` from the first of a month `n` decides, open at
/// its end.
pub(crate) fn validity(n: u32) -> Value {
    openehr_its::json::to_canonical_value(&DvInterval {
        lower: Some(DvDate {
            normal_status: None,
            normal_range: None,
            other_reference_ranges: None,
            magnitude_status: None,
            accuracy: None,
            value: format!("2026-{:02}-01", n % 12 + 1),
        }),
        upper: None,
        lower_unbounded: false,
        upper_unbounded: true,
        lower_included: true,
        upper_included: false,
    })
}

/// A fresh store, its party pool and a pool of the test's own role, which
/// reads a backend's CPU time ([`Cpu`]).
pub(crate) async fn party_store() -> (testkit::TestDb, sqlx::PgPool, Cpu) {
    let db = testkit::db().await.expect("testkit database");
    let pool = crate::db::domain_pool_from(&db.pool(), crate::db::domain::Domain::Party);
    let cpu = Cpu(db.pool());
    (db, pool, cpu)
}

/// The clock ticks a second of CPU time counts in `/proc/<pid>/stat`
/// (`sysconf(_SC_CLK_TCK)`, 100 on Linux).
const TICKS: u64 = 100;

/// Reads the CPU time a `PostgreSQL` backend has used, through a pool of the
/// test's own role, which may read the server's files (`pg_read_file`).
///
/// A statement's CPU time in its backend is the work it does: a busy runner
/// delays the statement and moves its wall time, while its CPU time stays
/// (#7619).
#[derive(Debug, Clone)]
pub(crate) struct Cpu(sqlx::PgPool);

impl Cpu {
    /// The user and system CPU time the backend `pid` has used so far: the
    /// `utime` and `stime` fields of `/proc/<pid>/stat` (Linux `proc(5)`), the
    /// 12th and 13th after the parenthesized command.
    pub(crate) async fn of(&self, pid: i32) -> Duration {
        let stat: String = sqlx::query_scalar("SELECT pg_read_file('/proc/' || $1 || '/stat')")
            .bind(pid.to_string())
            .fetch_one(&self.0)
            .await
            .expect("the backend's stat is read");
        let after = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
        let fields: Vec<&str> = after.split_whitespace().collect();
        let field = |at: usize| -> u64 {
            fields
                .get(at)
                .and_then(|f| f.parse().ok())
                .expect("a CPU time field of the backend's stat")
        };
        let ticks = field(11) + field(12);
        Duration::from_millis((ticks * 1000).div_euclid(TICKS))
    }
}

/// The backend of `conn`, whose CPU time [`Cpu::of`] reads.
pub(crate) async fn backend(conn: &mut sqlx::PgConnection) -> i32 {
    sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(conn)
        .await
        .expect("the backend pid")
}

/// The least of [`RUNS`] measures by `time` of a write of [`SMALL`] rows and
/// of one of [`LARGE`], as `(small, large)`.
///
/// The two sizes run in turn, so a load on the runner that comes and goes
/// meets both alike: timed one size after the other on a loaded runner, the
/// per-row ratio of a write whose ratio is 1.0 alone ranged from 0.58 to
/// 1.61 (#7234).
pub(crate) async fn fastest(mut time: impl AsyncFnMut(u32) -> Duration) -> (Duration, Duration) {
    let (mut small, mut large) = (Duration::MAX, Duration::MAX);
    for _ in 0..RUNS {
        small = small.min(time(SMALL).await);
        large = large.min(time(LARGE).await);
    }
    (small, large)
}

/// Asserts that `large`, the CPU time of [`LARGE`] rows, costs no more than
/// 1.5 times per row what `small`, the CPU time of [`SMALL`], does.
pub(crate) fn assert_linear(what: &str, small: Duration, large: Duration) {
    let per_small = small.as_secs_f64() / f64::from(SMALL);
    let per_large = large.as_secs_f64() / f64::from(LARGE);
    assert!(
        per_large <= 1.5 * per_small,
        "{what} per row: {per_large:.6} s at {LARGE} against {per_small:.6} s at {SMALL} \
         ({large:?} and {small:?})"
    );
}
