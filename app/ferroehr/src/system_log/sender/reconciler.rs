// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reconciler of held audit records (#5762): any replica, one at a time
//! under a lease, resolves the reservations whose records have been held
//! longer than a grace period.
//!
//! A reservation the write's domain holds belongs to a write that committed
//! while its process died before the release: its records are released,
//! exactly as the request wrote them, once. A reservation no domain holds
//! after the grace belongs to a write that never committed: its records are
//! discarded. A domain's reservation whose records were already released is
//! removed. The grace outlasts the statement timeout, so no commit still in
//! flight is taken for one that never happened.
//!
//! It looks once at start, then every [`EVERY`] while a write of this
//! replica held records in the last [`GRACE`] and while a look finds work,
//! and every [`REST_EVERY`] at rest: what a resting reconciler finds was
//! left by a replica that stopped, whose reservations it resolves at most
//! [`REST_EVERY`] after their grace (#7478). No specification governs the
//! reconciliation: our own design.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

use opentelemetry::KeyValue;
use sqlx::{Connection, PgPool};
use uuid::Uuid;

use crate::db::acquire::{acquire, tracked};
use crate::system_log::AuditError;
use crate::system_log::store::AuditStore;

/// How long a reservation's records may be held before the reconciler
/// resolves it: past the default statement timeout of one minute.
pub const GRACE: Duration = Duration::from_secs(120);

/// How often the reconciler looks while there may be work.
const EVERY: Duration = Duration::from_secs(10);

/// How often the reconciler looks at rest.
const REST_EVERY: Duration = Duration::from_secs(30);

/// The lease every replica's reconciler takes, so one resolves at a time.
const LEASE: &str = "SELECT pg_try_advisory_xact_lock(hashtext('audit.reservation_reconciler'), 0)";

/// The pools of the domains a write commits in.
#[derive(Debug, Clone)]
pub struct Domains {
    /// The clinical domain.
    pub clinical: PgPool,
    /// The party domain.
    pub party: PgPool,
}

/// What one reconciliation did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reconciled {
    /// Reservations whose records were released: their writes committed.
    pub released: u64,
    /// Reservations whose records were discarded: their writes never did.
    pub discarded: u64,
    /// Domain reservations removed whose records were released already.
    pub removed: u64,
}

impl Reconciled {
    /// Whether a process stopped between a write and its release: records
    /// were released or discarded. Removing spent reservations is the
    /// reconciler's routine work, since a committed write's release leaves
    /// its reservation to it (#5762).
    #[must_use]
    pub fn found_a_stop(&self) -> bool {
        self.released > 0 || self.discarded > 0
    }
}

/// What wakes the reconciler, and what it wakes.
#[derive(Debug, Clone, Default)]
pub(super) struct Wakes {
    /// Notified once a write of this replica held records.
    pub(super) held: Arc<Notify>,
    /// The chainer's wake, notified once a look released records.
    pub(super) chain: Arc<Notify>,
}

/// When the reconciler looks next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Schedule {
    /// The next look.
    next: Instant,
    /// Until when a look may find work at [`EVERY`].
    busy_until: Instant,
}

impl Schedule {
    /// The schedule of a reconciler started at `now`: it looks at once.
    fn start(now: Instant) -> Self {
        Self {
            next: now,
            busy_until: now,
        }
    }

    /// A write held records at `now`: their grace ends [`GRACE`] later.
    fn woken(&mut self, now: Instant) {
        self.busy_until = self.busy_until.max(now + GRACE + EVERY);
        self.next = self.next.min(now + EVERY);
    }

    /// A look ended at `now`, having `found` work.
    fn looked(&mut self, now: Instant, found: bool) {
        if found {
            self.busy_until = self.busy_until.max(now + EVERY);
        }
        self.next = now
            + if now < self.busy_until {
                EVERY
            } else {
                REST_EVERY
            };
    }
}

/// The reconciler's loop, until the runtime ends the task.
pub(super) async fn run(store: AuditStore, domains: Domains, wakes: Wakes) {
    let mut schedule = Schedule::start(Instant::now());
    loop {
        tokio::select! {
            () = wakes.held.notified() => {
                schedule.woken(Instant::now());
                continue;
            }
            () = tokio::time::sleep_until(schedule.next) => {}
        }
        let found = match reconcile(&store, &domains, GRACE).await {
            Ok(done) => {
                if done.released > 0 {
                    wakes.chain.notify_one();
                }
                done != Reconciled::default()
            }
            Err(error) => {
                tracing::error!(
                    error = %crate::error::ErrorChain::new(&error),
                    "the audit reservation reconciliation failed; it runs again"
                );
                true
            }
        };
        schedule.looked(Instant::now(), found);
    }
}

/// Resolve every reservation held longer than `grace`, under the lease; a
/// replica that does not get the lease does nothing this round.
///
/// The pass holds one connection at a time (#5929): it reads the held
/// reservations and the domains first, each on a connection it gives back
/// at once, then takes the lease and runs every audit statement of the
/// resolution on the lease's connection, and removes the spent domain
/// reservations once the lease has committed.
///
/// # Errors
/// [`AuditError::Store`] when a statement fails; a failure under the lease
/// resolves nothing, and the next pass starts over.
pub async fn reconcile(
    store: &AuditStore,
    domains: &Domains,
    grace: Duration,
) -> Result<Reconciled, AuditError> {
    tracked(async {
        let held = AuditStore::held_longer_than(&mut *acquire(&store.pool).await?, grace).await?;
        let metrics = crate::telemetry::access_path::metrics();
        metrics
            .reservations_held
            .record(u64::try_from(held.len()).unwrap_or(u64::MAX), &[]);
        metrics
            .reservation_age
            .record(held.first().map_or(0.0, |(_, age)| age.as_secs_f64()), &[]);
        let mut committed = Vec::new();
        let mut never = Vec::new();
        for (id, _age) in &held {
            if reserved_in(&domains.clinical, *id).await? || reserved_in(&domains.party, *id).await? {
                committed.push(*id);
            } else {
                never.push(*id);
            }
        }
        let old = [
            older_than(&domains.clinical, grace).await?,
            older_than(&domains.party, grace).await?,
        ];
        let mut lease = acquire(&store.pool).await?;
        let mut tx = lease.begin().await?;
        let leased: bool = sqlx::query_scalar(LEASE).fetch_one(&mut *tx).await?;
        if !leased {
            return Ok(Reconciled::default());
        }
        // NOTE: our own design (#5929), another replica's pass may have resolved some since the read.
        let ids: Vec<Uuid> = held.iter().map(|(id, _)| *id).collect();
        let still = AuditStore::held_among(&mut tx, &ids).await?;
        committed.retain(|id| still.contains(id));
        never.retain(|id| still.contains(id));
        let mut done = Reconciled::default();
        if !committed.is_empty() {
            AuditStore::release(&mut tx, &committed).await?;
            done.released = u64::try_from(committed.len()).unwrap_or(u64::MAX);
        }
        if !never.is_empty() {
            AuditStore::discard(&mut tx, &never).await?;
            done.discarded = u64::try_from(never.len()).unwrap_or(u64::MAX);
        }
        let mut spent = Vec::with_capacity(old.len());
        for old in old {
            let still_held = if old.is_empty() {
                Vec::new()
            } else {
                AuditStore::held_among(&mut tx, &old).await?
            };
            spent.push(
                old.into_iter()
                    .filter(|id| !still_held.contains(id))
                    .collect::<Vec<_>>(),
            );
        }
        // NOTE: our own design (#5762), the lease's transaction, which no request makes.
        tx.commit().await?;
        drop(lease);
        for (pool, spent) in [&domains.clinical, &domains.party].into_iter().zip(spent) {
            done.removed = done.removed.saturating_add(remove(pool, &spent).await?);
        }
        for (outcome, count) in [
            ("released", done.released),
            ("discarded", done.discarded),
            ("removed", done.removed),
        ] {
            metrics
                .reservations_reconciled
                .add(count, &[KeyValue::new("outcome", outcome)]);
        }
        if done.found_a_stop() {
            tracing::warn!(
                released = done.released,
                discarded = done.discarded,
                removed = done.removed,
                "audit reservations reconciled after a process stopped between a write and its release"
            );
        } else if done.removed > 0 {
            tracing::debug!(removed = done.removed, "spent audit reservations removed");
        }
        Ok(done)
    })
    .await
}

/// Whether the domain of `pool` holds the reservation `id`.
async fn reserved_in(pool: &PgPool, id: Uuid) -> Result<bool, AuditError> {
    let held: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM audit_reservation WHERE id = $1)")
            .bind(id)
            .fetch_one(&mut *acquire(pool).await?)
            .await?;
    Ok(held)
}

/// The reservations of `pool`'s domain taken longer than `grace` ago.
async fn older_than(pool: &PgPool, grace: Duration) -> Result<Vec<Uuid>, AuditError> {
    let old: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM audit_reservation WHERE taken_at < now() - make_interval(secs => $1)",
    )
    .bind(grace.as_secs_f64())
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    Ok(old)
}

/// Remove `spent` from `pool`'s domain: reservations whose records no longer
/// wait held, released or discarded; returns how many.
async fn remove(pool: &PgPool, spent: &[Uuid]) -> Result<u64, AuditError> {
    if spent.is_empty() {
        return Ok(0);
    }
    let removed = sqlx::query("DELETE FROM audit_reservation WHERE id = ANY($1)")
        .bind(spent)
        .execute(&mut *acquire(pool).await?)
        .await?
        .rows_affected();
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::{EVERY, GRACE, REST_EVERY, Reconciled, Schedule};
    use tokio::time::Instant;

    #[test]
    fn a_started_reconciler_looks_at_once_then_rests() {
        let start = Instant::now();
        let mut schedule = Schedule::start(start);
        assert_eq!(schedule.next, start);
        schedule.looked(start, false);
        assert_eq!(
            schedule.next,
            start + REST_EVERY,
            "nothing found, no write: at rest"
        );
    }

    #[test]
    fn a_held_write_keeps_the_short_cadence_past_its_grace() {
        let start = Instant::now();
        let mut schedule = Schedule::start(start);
        schedule.looked(start, false);
        schedule.woken(start);
        assert_eq!(
            schedule.next,
            start + EVERY,
            "a wake brings the look forward"
        );
        let mut now = start + EVERY;
        while now < start + GRACE + EVERY {
            schedule.looked(now, false);
            assert_eq!(
                schedule.next,
                now + EVERY,
                "within the grace of the write at {now:?}"
            );
            now = schedule.next;
        }
        schedule.looked(now, false);
        assert_eq!(
            schedule.next,
            now + REST_EVERY,
            "past the grace and nothing found"
        );
    }

    #[test]
    fn a_look_that_found_work_looks_again_soon() {
        let start = Instant::now();
        let mut schedule = Schedule::start(start);
        schedule.looked(start, true);
        assert_eq!(schedule.next, start + EVERY);
    }

    #[test]
    fn removing_spent_reservations_is_no_stop() {
        let routine = Reconciled {
            removed: 107,
            ..Reconciled::default()
        };
        assert!(!routine.found_a_stop());
        for stopped in [
            Reconciled {
                released: 1,
                ..routine
            },
            Reconciled {
                discarded: 1,
                ..routine
            },
        ] {
            assert!(stopped.found_a_stop(), "{stopped:?}");
        }
    }
}
