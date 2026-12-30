// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The planner statistics autovacuum has not collected: the partitioned
//! parents', which it never collects (#4453), and a table's that a bulk
//! write left behind (#7488).
//!
//! The planner estimates a join over `node` or `version` from the parent's own
//! statistics, and "partitioned tables are not processed by autovacuum", so
//! they come only from a manual `ANALYZE` of the parent, run when it is
//! populated and again as its partitions change (PostgreSQL 18, §24.1.3
//! Updating Planner Statistics, and the `ANALYZE` reference page; #4438).
//!
//! Autovacuum analyzes a table once its rows changed since the last analyze
//! pass `autovacuum_analyze_threshold` plus `autovacuum_analyze_scale_factor`
//! of its rows, but only when its launcher next visits the database, once
//! every `autovacuum_naptime` (PostgreSQL 18, §24.1.6 The Autovacuum Daemon),
//! so the queries right after a bulk load plan on the statistics of before
//! it; PostgreSQL asks for an `ANALYZE` after a bulk load (§14.4.9 Run
//! ANALYZE Afterwards).
//!
//! [`refresh`] runs `ANALYZE ONLY` on every partitioned table of the stores,
//! which collects the parent's statistics and leaves its partitions to
//! autovacuum, on every table whose changed rows passed the point at which
//! autovacuum would analyze it, and on `ehr` while autovacuum has never
//! analyzed it: a table below the autoanalyze threshold (50 rows plus 10 %)
//! would otherwise stay without statistics. [`scheduled`] runs it at boot, 1,
//! 5 and 15 minutes later, so a server that starts on an empty or young store
//! plans on its parents' statistics within minutes of its first writes, and
//! then every [`REFRESH_INTERVAL`] (#7687). A store that grows between those
//! offsets is refreshed as it grows: when this process has committed each of
//! [`GROWN_AT`] versions, [`Reach::Grown`] analyzes what they left behind, so
//! the first queries of a new store plan on what it holds (#8471). Compositions reach
//! those marks by a count of their own, for an import may register thousands of EHRs
//! first: their statuses pass every mark, and leave so many rows that the first
//! compositions are no tenth of them. After a bulk
//! load, an archive load or a `scaleseed` seed, [`refresh_loaded`] analyzes
//! every table of the stores it wrote, since a backend reports its changed rows to the
//! statistics a moment after its writes commit (§27.2 The Cumulative
//! Statistics System).
//!
//! No openEHR spec governs planner statistics: our own design.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sqlx::{PgConnection, PgPool};
use tokio::sync::Notify;

use crate::db::DbError;
use crate::db::acquire::acquire;
use crate::db::domain::{Domain, DomainPools};
use crate::versioning::Kind;

/// The stores whose partitioned parents the AQL and storage statements join.
pub const STORES: [Domain; 2] = [Domain::Clinical, Domain::Party];

/// How often [`scheduled`] refreshes the parents' statistics once the early
/// refreshes have run.
pub const REFRESH_INTERVAL: Duration = Duration::from_hours(1);

/// When [`scheduled`] refreshes after boot, as offsets from it.
pub const EARLY_REFRESHES: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_mins(1),
    Duration::from_mins(5),
    Duration::from_mins(15),
];

/// The versions this process has committed at which [`scheduled`] refreshes a
/// store that grew, each four times the one before; past the last of them
/// autovacuum's own visits keep up.
pub const GROWN_AT: [u64; 5] = [64, 256, 1_024, 4_096, 16_384];

/// How long after a mark of [`GROWN_AT`] the refresh waits, since a backend
/// reports its changed rows at most once a second (PostgreSQL 18, §27.2 The
/// Cumulative Statistics System).
const REPORTED_AFTER: Duration = Duration::from_secs(1);

/// The versions committed, the compositions among them, and the wake of whoever waits for the next mark of
/// [`GROWN_AT`].
#[derive(Debug, Default)]
pub struct Growth {
    committed: AtomicU64,
    compositions: AtomicU64,
    grown: Notify,
}

impl Growth {
    /// No version committed yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            committed: AtomicU64::new(0),
            compositions: AtomicU64::new(0),
            grown: Notify::const_new(),
        }
    }

    /// Counts one committed version, and wakes the waiter when it is one of
    /// [`GROWN_AT`].
    pub fn count(&self) {
        self.reach(&self.committed);
    }

    /// Counts one committed version that is a composition, and wakes the waiter when
    /// it is one of [`GROWN_AT`] of either.
    pub fn count_composition(&self) {
        self.reach(&self.compositions);
        self.count();
    }

    /// Counts one committed version of `kind`: a composition for both counts, any other
    /// for the versions alone.
    pub(crate) fn count_of(&self, kind: Kind) {
        if kind == Kind::Composition {
            self.count_composition();
        } else {
            self.count();
        }
    }

    /// The compositions committed.
    #[must_use]
    pub fn compositions(&self) -> u64 {
        self.compositions.load(Ordering::Relaxed)
    }

    /// Adds one to `count`, and wakes the waiter at a mark.
    fn reach(&self, count: &AtomicU64) {
        let reached = count.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        if GROWN_AT.contains(&reached) {
            self.grown.notify_one();
        }
    }

    /// Waits for the next mark; one passed while nobody waited answers at once.
    pub async fn grown(&self) {
        self.grown.notified().await;
    }
}

/// The versions this process committed, over every store.
pub static COMMITTED: Growth = Growth::new();

/// The tables one [`refresh`] analyzed, and the ones its role may not.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Refreshed {
    /// The schema-qualified tables analyzed.
    pub analyzed: Vec<String>,
    /// The schema-qualified tables the role holds no `MAINTAIN` privilege on.
    pub refused: Vec<String>,
}

impl Refreshed {
    fn absorb(&mut self, other: Self) {
        self.analyzed.extend(other.analyzed);
        self.refused.extend(other.refused);
    }
}

/// Which tables a refresh analyzes beside the partitioned parents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// `ehr` while never analyzed, and every table whose changed rows passed
    /// the point at which autovacuum analyzes it.
    Behind,
    /// As [`Reach::Behind`], and a partitioned parent only when a partition of
    /// it passed that point, so an established store that a few writes did not
    /// move analyzes nothing. The nodes too while their statistics know of less than a
    /// quarter of the compositions this process alone has committed.
    Grown {
        /// The compositions this process committed.
        compositions: u64,
    },
    /// Every table: a bulk load wrote them.
    Loaded,
}

/// The tables of `schemas` whose statistics a refresh keeps: the
/// partitioned parents, `ehr` while never analyzed, every table whose
/// changed rows passed the point at which autovacuum analyzes it (the
/// stores set no per-table threshold), and every table when `$2` says a bulk
/// load wrote them; when `$3` says the store grew, a parent only while a
/// partition of it is behind. `$4` is the compositions this process committed, and
/// the index over their start times, whose rows an `ANALYZE` counts, tells how many
/// the statistics know of.
const TARGETS_SQL: &str = "SELECT format('%I.%I', n.nspname, c.relname), \
     has_table_privilege(c.oid, 'MAINTAIN') \
     FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     LEFT JOIN pg_stat_all_tables s ON s.relid = c.oid \
     WHERE n.nspname = ANY($1) \
       AND ((c.relkind = 'p' AND (NOT $3 OR EXISTS ( \
                SELECT FROM pg_inherits i JOIN pg_class p ON p.oid = i.inhrelid \
                  JOIN pg_stat_all_tables ps ON ps.relid = p.oid \
                 WHERE i.inhparent = c.oid AND ps.n_mod_since_analyze > \
                    current_setting('autovacuum_analyze_threshold')::float8 \
                    + current_setting('autovacuum_analyze_scale_factor')::float8 \
                      * greatest(p.reltuples, 0)))) \
            OR (c.relkind = 'r' AND c.relname = 'ehr' \
                AND s.last_analyze IS NULL AND s.last_autoanalyze IS NULL) \
            OR (c.relkind = 'r' AND c.relname <> '_sqlx_migrations' AND $2) \
            OR (c.relkind = 'r' AND c.relname <> '_sqlx_migrations' \
                AND s.n_mod_since_analyze > \
                    current_setting('autovacuum_analyze_threshold')::float8 \
                    + current_setting('autovacuum_analyze_scale_factor')::float8 \
                      * greatest(c.reltuples, 0)) \
            OR EXISTS ( \
                SELECT FROM pg_index x JOIN pg_class i ON i.oid = x.indexrelid \
                 WHERE x.indrelid = c.oid AND i.relname = 'idx_node_hot_composition_start' \
                   AND greatest(i.reltuples, 16) * 4 <= $4)) \
     ORDER BY 1";

/// Analyze the partitioned parents of `schemas` and the tables of them
/// `reach` names: with [`Reach::Behind`], every table a write left behind its
/// statistics and `ehr` while autovacuum has never analyzed it.
///
/// A table the role may not maintain is listed in [`Refreshed::refused`]
/// rather than analyzed, since `ANALYZE` would skip it with only a warning.
///
/// # Errors
/// [`DbError::Sqlx`] when the catalog read or an `ANALYZE` fails.
pub async fn refresh(
    conn: &mut PgConnection,
    schemas: &[&str],
    reach: Reach,
) -> Result<Refreshed, DbError> {
    let (grown, compositions) = match reach {
        Reach::Grown { compositions } => (true, i64::try_from(compositions).unwrap_or(i64::MAX)),
        Reach::Behind | Reach::Loaded => (false, 0),
    };
    let targets: Vec<(String, bool)> = sqlx::query_as(TARGETS_SQL)
        .bind(schemas)
        .bind(reach == Reach::Loaded)
        .bind(grown)
        .bind(compositions)
        .fetch_all(&mut *conn)
        .await?;
    let mut refreshed = Refreshed::default();
    for (table, allowed) in targets {
        if !allowed {
            refreshed.refused.push(table);
            continue;
        }
        // The name is `format('%I.%I')` over the catalog, quoted as an
        // identifier; ANALYZE takes no bind placeholder.
        sqlx::query(sqlx::AssertSqlSafe(format!("ANALYZE ONLY {table}")))
            .execute(&mut *conn)
            .await?;
        refreshed.analyzed.push(table);
    }
    Ok(refreshed)
}

/// [`refresh`] of one store on the pool that serves it.
///
/// # Errors
/// [`DbError::Acquire`] when the pool yields no connection, or whatever
/// [`refresh`] returns.
pub async fn refresh_store(pool: &PgPool, store: Domain) -> Result<Refreshed, DbError> {
    let mut conn = acquire(pool).await?;
    refresh(&mut conn, &[store.as_str()], Reach::Behind).await
}

/// [`refresh`] of what the writes to each store left behind
/// ([`Reach::Grown`]) once this process committed `compositions`, on its own pool.
///
/// # Errors
/// [`DbError::Acquire`] when a pool yields no connection, or whatever
/// [`refresh`] returns for the first store that fails.
pub async fn refresh_grown(pools: &DomainPools, compositions: u64) -> Result<Refreshed, DbError> {
    let reach = Reach::Grown { compositions };
    let mut refreshed = Refreshed::default();
    for store in STORES {
        let mut conn = acquire(pools.get(store)).await?;
        refreshed.absorb(refresh(&mut conn, &[store.as_str()], reach).await?);
    }
    Ok(refreshed)
}

/// Analyze every table of `store` and its partitioned parents on the pool that
/// serves it, after a bulk load wrote them (PostgreSQL 18, §14.4.9 Run
/// ANALYZE Afterwards).
///
/// # Errors
/// [`DbError::Acquire`] when the pool yields no connection, or
/// [`DbError::Sqlx`] when the catalog read or an `ANALYZE` fails.
pub async fn refresh_loaded_store(pool: &PgPool, store: Domain) -> Result<Refreshed, DbError> {
    let mut conn = acquire(pool).await?;
    refresh(&mut conn, &[store.as_str()], Reach::Loaded).await
}

/// [`refresh_loaded_store`] of each store on its own pool.
///
/// # Errors
/// Whatever [`refresh_loaded_store`] returns for the first store that fails.
pub async fn refresh_loaded(pools: &DomainPools) -> Result<Refreshed, DbError> {
    let mut refreshed = Refreshed::default();
    for store in STORES {
        refreshed.absorb(refresh_loaded_store(pools.get(store), store).await?);
    }
    Ok(refreshed)
}

/// [`refresh`] of each store on its own pool, so each runs under the role that
/// serves the store.
///
/// # Errors
/// Whatever [`refresh_store`] returns for the first store that fails.
pub async fn refresh_pools(pools: &DomainPools) -> Result<Refreshed, DbError> {
    let mut refreshed = Refreshed::default();
    for store in STORES {
        refreshed.absorb(refresh_store(pools.get(store), store).await?);
    }
    Ok(refreshed)
}

/// Log one refresh's outcome: what was analyzed at debug, a refused table or
/// a failure as a warning.
pub fn report(outcome: &Result<Refreshed, DbError>) {
    match outcome {
        Ok(refreshed) => {
            tracing::debug!(
                analyzed = ?refreshed.analyzed,
                "refreshed the planner statistics autovacuum has not collected"
            );
            if !refreshed.refused.is_empty() {
                tracing::warn!(
                    refused = ?refreshed.refused,
                    "the database role holds no MAINTAIN privilege on these tables, so \
                     their planner statistics stay as they are; grant MAINTAIN on them \
                     (PostgreSQL 18, \"Privileges\") or ANALYZE them out of band"
                );
            }
        }
        Err(error) => tracing::warn!(
            error = %error,
            "refreshing the planner statistics autovacuum has not collected failed"
        ),
    }
}

/// Refresh the parents' statistics at each of [`EARLY_REFRESHES`] and then
/// every [`REFRESH_INTERVAL`], and what [`COMMITTED`] left behind at each of
/// [`GROWN_AT`].
pub async fn scheduled(pools: DomainPools) {
    let by_the_clock = refreshing(&EARLY_REFRESHES, REFRESH_INTERVAL, || async {
        report(&refresh_pools(&pools).await);
    });
    tokio::join!(by_the_clock, following_growth(&pools));
}

/// Refreshes what [`COMMITTED`] left behind at each of [`GROWN_AT`]. It ends
/// only when the runtime drops it.
#[expect(
    clippy::infinite_loop,
    reason = "a background task runs until the runtime drops it"
)]
async fn following_growth(pools: &DomainPools) {
    loop {
        COMMITTED.grown().await;
        tokio::time::sleep(REPORTED_AFTER).await;
        report(&refresh_grown(pools, COMMITTED.compositions()).await);
    }
}

/// Run `refresh` at each offset of `early` from now, then every `then` after
/// the last of them. It ends only when the runtime drops it, as
/// `crate::support::watch` does.
pub async fn refreshing<R: Future<Output = ()>>(
    early: &[Duration],
    then: Duration,
    mut refresh: impl FnMut() -> R,
) {
    let start = tokio::time::Instant::now();
    let last = early.last().copied().unwrap_or_default();
    let later = std::iter::successors(Some(last.saturating_add(then)), |at| {
        Some(at.saturating_add(then))
    });
    for offset in early.iter().copied().chain(later) {
        tokio::time::sleep_until(start + offset).await;
        refresh().await;
    }
}
