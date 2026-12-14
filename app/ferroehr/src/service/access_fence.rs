// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access fences, as the service raises and checks them (#6851, #6854).
//!
//! A change of the party copies answers only once the fences of the parties
//! it changed are raised in the clinical database and every clinical
//! statement holding a snapshot from before then has ended
//! ([`FerroEhrService::answer_fences`]): a commit statement that started
//! before cannot see them, so it lands before the answer, and one that
//! starts after reads them. Where the party domain shares the clinical
//! database its commit raised them itself; elsewhere the service copies them,
//! holding one pool's connection at a time. A write outside a request copies
//! its own before it returns ([`FerroEhrService::copying_fences`], #7002), so
//! a copier copies only what a crash left: at boot ([`FerroEhrService::prepare_fences`]),
//! at least every [`SAFETY`], and at once when a write outside a tracked scope
//! raised one. Nothing notifies it. A guarded commit checks the fences of the
//! parties its decision read ([`FerroEhrService::fenced`]). No openEHR spec
//! governs the copies or their fences: our own design.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::party_binding::fence;
use crate::storage::error::StorageError;
use crate::storage::version_repo::fence::FenceHeld;
use crate::storage::version_repo::guarded::OwnFence;

use super::FerroEhrService;

/// The longest the copier waits before it copies what a crash left.
const SAFETY: Duration = Duration::from_secs(60);

/// The bound on the wait for the clinical transactions in flight when a
/// fence was raised, when the clinical session runs without a
/// `statement_timeout`.
const UNBOUNDED_WAIT: Duration = Duration::from_secs(60);

/// The longest pause between two looks at the transactions waited on.
const LONGEST_PAUSE: Duration = Duration::from_millis(50);

/// The fences of a change were raised, and the clinical transactions in
/// flight then did not end within the bound.
#[derive(Debug, thiserror::Error)]
#[error(
    "the clinical transactions in flight when the access fences were raised did not end in time"
)]
struct InFlight;

/// The fences of a change could not be raised in the clinical database.
#[derive(Debug, thiserror::Error)]
#[error("the access fences of a change could not be raised")]
struct Unraised(#[source] StorageError);

/// The message of the `503` a change answers when its fences are not raised
/// or the wait for them does not end in time.
const UNRAISED: &str = "the change is stored, and the access state it moves is still being \
                        raised; ask again shortly";

impl FerroEhrService {
    /// Runs `fut`, a write outside a request, and copies the fences it raised
    /// before it returns, as a request does before it answers
    /// ([`Self::answer_fences`], #7002); inside a request, which answers them
    /// itself, runs `fut` alone. A copy that fails is logged and left to the
    /// copier, which it wakes; the write has committed.
    pub async fn copying_fences<F: Future>(&self, fut: F) -> F::Output {
        if fence::tracked() {
            return fut.await;
        }
        let (output, changed) = fence::tracking(fut).await;
        // NOTE: our own design (#7002), a write that noted no change may still have raised a fence
        // through a trigger, so the uncopied fences are read either way; only a noted change waits
        // for the clinical statements in flight.
        let copied = if changed {
            self.answer_fences().await
        } else {
            self.raise_fences()
                .await
                .map_err(|error| ServiceError::overloaded(UNRAISED, Unraised(error)))
        };
        if let Err(error) = copied {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the access fences of a write outside a request were not raised; the copier \
                 raises them"
            );
            fence::wake_copier();
        }
        output
    }

    /// Runs the fence copier in a task the returned handle stops: it copies
    /// the fences the clinical database has not seen at least once a minute,
    /// for what a crash left, and at once when a write outside a tracked scope
    /// raised one. Called once the service is assembled.
    #[must_use = "the handle stops the copier when the server drains"]
    pub fn spawn_fence_copier(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(copier(Arc::clone(self)))
    }

    /// Prepares the fences at boot: sets whether party changes raise their
    /// fences through the clinical door, from the database the clinical pool
    /// serves, and the epoch this store has now, which raises the sentinel
    /// only when the epoch moved (a restore, `party/0011`); reads the key and
    /// the epoch; and copies what a crash left uncopied. A boot that cannot
    /// read the key refuses to start.
    ///
    /// # Errors
    /// [`StorageError`] when either pool does not answer or the party store
    /// holds no key.
    pub async fn prepare_fences(&self) -> Result<(), StorageError> {
        let clinical: fence::Clinical = sqlx::query_as(
            "SELECT s.system_identifier::text AS system, current_database()::text AS database, \
                    (SELECT coalesce(max(f.epoch_order), 0) FROM access_fence f \
                      WHERE f.key = '\\x00000000000000000000000000000000'::bytea) AS floor \
             FROM pg_control_system() s",
        )
        .fetch_one(&mut *acquire(&self.pool).await?)
        .await?;
        let door = fence::set_mode(&mut *acquire(&self.demographic_pool).await?, &clinical).await?;
        self.grants.forget_fence();
        self.grants.load_fence().await?;
        // NOTE: tokio OnceCell::set, a second boot of one service keeps the mode it read first.
        match self.fence_door.set(door) {
            Ok(()) | Err(_) => {}
        }
        self.raise_fences().await
    }

    /// Copies the fences the clinical database has not seen from the party
    /// store, a page at a time, holding one pool's connection at a time, and
    /// notes them copied once they are raised; first it moves the epoch, and
    /// raises the sentinel, when the store's epoch moved, and then forgets the
    /// key and epoch this service holds, so its next write reads them again.
    ///
    /// # Errors
    /// [`StorageError`] when either pool does not answer; the rows stay for
    /// the next round.
    pub async fn raise_fences(&self) -> Result<(), StorageError> {
        // NOTE: our own design (#6851), a restore or a promotion under running replicas moves the
        // epoch, which each copy catches before it copies, on a reconnect or within SAFETY.
        if fence::epoch_moved(&mut *acquire(&self.demographic_pool).await?).await? {
            let floor = fence::clinical_floor(&mut *acquire(&self.pool).await?).await?;
            if fence::refresh_epoch(&mut *acquire(&self.demographic_pool).await?, floor).await? {
                self.grants.forget_fence();
            }
        }
        loop {
            let uncopied = fence::uncopied(&mut *acquire(&self.demographic_pool).await?).await?;
            if uncopied.parties.is_empty() {
                return Ok(());
            }
            let full = i64::try_from(uncopied.parties.len()).is_ok_and(|n| n >= fence::PAGE);
            self.seams.before_fence_copy().await;
            sqlx::query(
                "INSERT INTO access_fence AS f (key, revision, xact, epoch, epoch_order) \
                 SELECT t.key, t.revision, t.xact::xid8, $4, $5 \
                 FROM unnest($1::bytea[], $2::bigint[], $3::text[]) AS t (key, revision, xact) \
                 ON CONFLICT (key) DO UPDATE \
                    SET revision = EXCLUDED.revision, xact = EXCLUDED.xact, epoch = EXCLUDED.epoch, \
                        epoch_order = EXCLUDED.epoch_order \
                  WHERE EXCLUDED.epoch_order > f.epoch_order \
                     OR (EXCLUDED.epoch_order = f.epoch_order AND EXCLUDED.revision > f.revision)",
            )
            .bind(&uncopied.keys)
            .bind(&uncopied.revisions)
            .bind(&uncopied.xacts)
            .bind(uncopied.epoch)
            .bind(uncopied.epoch_order)
            .execute(&mut *acquire(&self.pool).await?)
            .await?;
            self.seams.after_fence_copy().await;
            fence::copied(&mut *acquire(&self.demographic_pool).await?, &uncopied).await?;
            if !full {
                return Ok(());
            }
        }
    }

    /// Answers a request that changed the party copies only once their
    /// fences hold: copied, where party commits do not raise them through the
    /// clinical door, and every clinical statement holding a snapshot from
    /// before then ended.
    ///
    /// # Errors
    /// A retryable `503` when the fences cannot be raised or the wait does not
    /// end within the bound; the change itself is stored.
    pub async fn answer_fences(&self) -> Result<(), ServiceError> {
        if !self.fence_door.get().copied().unwrap_or(false) {
            self.raise_fences()
                .await
                .map_err(|error| ServiceError::overloaded(UNRAISED, Unraised(error)))?;
        }
        self.drain_in_flight().await
    }

    /// Waits until every clinical transaction that may land a write without
    /// seeing the fences has ended, at most twice the `statement_timeout`,
    /// handing its connection back between looks
    /// ([`crate::db::acquire::handoff`]).
    ///
    /// The first look, after the fences committed, names each clinical-role
    /// session holding a snapshot (a statement running) or a transaction id
    /// (a transaction that wrote) by its process and transaction start
    /// (PostgreSQL 19, "The Cumulative Statistics System", `pg_stat_activity`),
    /// but an AQL read running with no transaction id
    /// ([`crate::aql::exec::READ_MARK`]); the wait lasts until none remains.
    /// A later statement reads the fences; the look runs as the clinical role.
    ///
    /// # Errors
    /// A retryable `503` when a look fails or the bound passes.
    async fn drain_in_flight(&self) -> Result<(), ServiceError> {
        let unraised = |error: StorageError| ServiceError::overloaded(UNRAISED, Unraised(error));
        // NOTE: PostgreSQL 19, "Run-time Statistics", track_activities: a session that turned it
        // off shows no xact_start, so its process is waited on while it holds a snapshot or an id.
        let (pids, started, timeout): (Vec<i32>, Vec<String>, f64) = sqlx::query_as(
            "SELECT coalesce(array_agg(a.pid ORDER BY a.pid), '{}'), \
                    coalesce(array_agg(coalesce(a.xact_start::text, '') ORDER BY a.pid), '{}'), \
                    2 * EXTRACT(EPOCH FROM current_setting('statement_timeout')::interval)::float8 \
             FROM pg_stat_activity a \
             WHERE a.datname = current_database() AND a.usename = current_user \
               AND a.pid <> pg_backend_pid() \
               AND (a.backend_xmin IS NOT NULL OR a.backend_xid IS NOT NULL) \
               AND NOT coalesce(a.backend_xid IS NULL AND a.state = 'active' \
                                 AND starts_with(a.query, $1), false)",
        )
        .bind(crate::aql::exec::READ_MARK)
        .fetch_one(
            &mut *acquire(&self.pool)
                .await
                .map_err(StorageError::from)
                .map_err(unraised)?,
        )
        .await
        .map_err(StorageError::from)
        .map_err(unraised)?;
        let bound = if timeout > 0.0 {
            Duration::try_from_secs_f64(timeout).unwrap_or(UNBOUNDED_WAIT) + LONGEST_PAUSE
        } else {
            UNBOUNDED_WAIT
        };
        let deadline = tokio::time::Instant::now() + bound;
        let mut pause = Duration::from_millis(1);
        let mut running = i64::try_from(pids.len()).unwrap_or(i64::MAX);
        while running > 0 {
            if tokio::time::Instant::now() >= deadline {
                return Err(ServiceError::overloaded(UNRAISED, InFlight));
            }
            crate::db::acquire::handoff(tokio::time::sleep(pause)).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
            running = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity a \
                  JOIN unnest($1::int[], $2::text[]) AS t (pid, started) \
                    ON a.pid = t.pid AND coalesce(a.xact_start::text, '') = t.started \
                   AND (t.started <> '' OR a.backend_xmin IS NOT NULL OR a.backend_xid IS NOT NULL)",
            )
            .bind(&pids)
            .bind(&started)
            .fetch_one(
                &mut *acquire(&self.pool)
                    .await
                    .map_err(StorageError::from)
                    .map_err(unraised)?,
            )
            .await
            .map_err(StorageError::from)
            .map_err(unraised)?;
        }
        Ok(())
    }

    /// Removes the clinical fences of the erased parties `parties`, after
    /// the erasure committed, which raised the sentinel; a failure is logged,
    /// since a digest no key reverses names no one.
    pub(crate) async fn erase_fences(&self, parties: &[crate::ids::VoId]) {
        let removed = async {
            let state = self.grants.load_fence().await?;
            let keys: Vec<[u8; fence::DIGEST]> =
                parties.iter().map(|p| state.key.digest(p.0)).collect();
            sqlx::query("DELETE FROM access_fence WHERE key = ANY($1)")
                .bind(&keys)
                .execute(&mut *acquire(&self.pool).await?)
                .await?;
            Ok::<(), StorageError>(())
        };
        if let Err(error) = removed.await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the erased parties' access fences were not removed from the clinical database"
            );
        }
    }

    /// What a clinical write of the running request checks
    /// ([`crate::party_binding::request::decision`]): nothing when it decided
    /// on no party copy; a refusal when it read a copy no read confirmed, or
    /// holds no fence key for the epoch; otherwise the snapshot its decision
    /// rested on, the digests of the parties it read the copies by and the
    /// epoch of the key that digested them.
    #[must_use]
    pub(crate) fn fenced(&self) -> Fenced {
        use crate::party_binding::request::Decision;
        let state = self.grants.fence_state();
        let decided = crate::party_binding::request::decision(|snapshot, parties| {
            state.map(|state| FenceHeld {
                snapshot: Arc::clone(snapshot),
                keys: parties
                    .iter()
                    .map(|party| state.key.digest(*party))
                    .collect(),
                epoch: state.epoch,
            })
        });
        match decided {
            Decision::Unchecked => Fenced::Unchecked,
            Decision::Unconfirmed | Decision::On(None) => Fenced::Refused,
            Decision::On(Some(held)) => Fenced::Held(held),
        }
    }

    /// The fences a COMPOSITION write whose guarded statement proves its
    /// copies held at its own snapshot reads at that snapshot (#7658): the
    /// parties the request read the copies by, digested under the fence key
    /// this replica holds, as [`Self::fenced`] reads them once a gate read
    /// confirmed the copies.
    ///
    /// # Errors
    /// `access-refreshing` when this replica holds no fence key, as
    /// [`Self::fenced`] refuses.
    pub(crate) fn fenced_at_own(&self) -> Result<OwnFence, ServiceError> {
        let state = self
            .grants
            .fence_state()
            .ok_or_else(ServiceError::access_refreshing)?;
        Ok(OwnFence {
            keys: crate::party_binding::request::unread::decided_parties()
                .iter()
                .map(|party| state.key.digest(*party))
                .collect(),
            epoch: state.epoch,
        })
    }

    /// The fences a recorded clinical write of the running request checks
    /// after its last write ([`Self::fenced`]); `None` when it decided on no
    /// party copy.
    ///
    /// # Errors
    /// `access-refreshing` when it is refused before any check.
    pub(crate) async fn fence_to_check(&self) -> Result<Option<FenceHeld>, ServiceError> {
        self.seams.before_fence_check().await;
        match self.fenced() {
            Fenced::Unchecked => Ok(None),
            Fenced::Refused => Err(ServiceError::access_refreshing()),
            Fenced::Held(held) => Ok(Some(held)),
        }
    }

    /// Refuses a recorded clinical write, on its transaction `tx` after its
    /// last write and before its commit, when the fences `held` do not hold.
    /// The transaction holds its transaction id by then, so a withdrawal's
    /// answer waits for it to end ([`Self::answer_fences`]).
    ///
    /// # Errors
    /// `access-refreshing` when it is refused, and the database error of the
    /// check.
    pub(crate) async fn fence_hold(
        &self,
        tx: &mut sqlx::PgConnection,
        held: Option<&FenceHeld>,
    ) -> Result<(), ServiceError> {
        let Some(held) = held else {
            return Ok(());
        };
        if crate::storage::version_repo::fence::check(tx, held).await? {
            return Ok(());
        }
        self.forget_fence_if_rekeyed(tx).await;
        Err(ServiceError::access_refreshing())
    }

    /// Drops the fence key and epoch this replica holds when the sentinel in
    /// the clinical database names another epoch, after a refused write, on
    /// `conn`: a restore, a promotion or a new key moved it. A refusal for a
    /// party's fence keeps them, so the writes of other parties go on.
    pub async fn forget_fence_if_rekeyed(&self, conn: &mut sqlx::PgConnection) {
        let Some(held) = self.grants.fence_state() else {
            return;
        };
        let moved: Result<Option<bool>, sqlx::Error> = sqlx::query_scalar(
            "SELECT f.epoch <> $1 FROM access_fence f \
             WHERE f.key = '\\x00000000000000000000000000000000'::bytea",
        )
        .bind(held.epoch)
        .fetch_optional(&mut *conn)
        .await;
        // NOTE: our own design (#6851), a sentinel that cannot be read drops the key, so the next
        // write reads it again rather than judging under one that may be stale.
        if !matches!(moved, Ok(None | Some(false))) {
            self.grants.forget_fence();
        }
    }
}

/// What a clinical write checks of the access fences ([`FerroEhrService::fenced`]).
#[derive(Debug)]
pub(crate) enum Fenced {
    /// Its decision rested on no party copy.
    Unchecked,
    /// It is refused before it is written.
    Refused,
    /// The fences it reads.
    Held(FenceHeld),
}

/// The detached loop behind [`FerroEhrService::spawn_fence_copier`].
#[expect(
    clippy::infinite_loop,
    reason = "the task ends when its handle aborts it or the runtime drops it, and `-> !` \
              cannot be spawned on stable"
)]
async fn copier(service: Arc<FerroEhrService>) {
    loop {
        // NOTE: our own design (#7002), the timeout is the safety bound, not a refusal.
        let _woken = tokio::time::timeout(SAFETY, fence::copier_woken()).await;
        // NOTE: our own design (#6851), no change waits on what the copier raises, so no
        // in-flight drain follows; a change raises and drains its own fences (answer_fences).
        if let Err(error) = service.raise_fences().await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the access fences a crash left could not be raised; the copier tries again"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::Fenced;
    use crate::db::domain::DomainPools;
    use crate::party_binding::request;
    use crate::service::FerroEhrService;

    /// A service over a pool that never connects.
    fn service() -> FerroEhrService {
        let pool = sqlx::PgPool::connect_lazy("postgres://localhost/unused").expect("a lazy pool");
        FerroEhrService::new(&DomainPools::from_shared(&pool))
    }

    /// A writing request that read a party copy no read of the store
    /// confirmed is refused, and one that confirmed its copies is refused
    /// while the service holds no fence key; one that read no copy is not
    /// checked.
    #[tokio::test]
    async fn a_write_fails_closed_without_a_confirmed_decision_or_a_key() {
        let svc = service();
        let unconfirmed = request::scope(true, async {
            request::consulted(uuid::Uuid::now_v7());
            matches!(svc.fenced(), Fenced::Refused)
        })
        .await;
        assert!(unconfirmed, "a copy no read confirmed refuses the write");
        let keyless = request::scope(true, async {
            request::consulted(uuid::Uuid::now_v7());
            request::confirmed(&Arc::new("10:10:".parse().expect("a snapshot")));
            matches!(svc.fenced(), Fenced::Refused)
        })
        .await;
        assert!(keyless, "no fence key held refuses the write");
        let unchecked =
            request::scope(true, async { matches!(svc.fenced(), Fenced::Unchecked) }).await;
        assert!(
            unchecked,
            "a request that read no party copy is not checked"
        );
    }

    /// A change noted outside a tracked scope, by a write that runs neither in
    /// a request nor through `copying_fences`, wakes this process's copier,
    /// which copies the fence well inside its safety bound, with no
    /// notification (#7002).
    #[tokio::test]
    async fn a_change_noted_outside_a_tracked_scope_wakes_the_copier() {
        use crate::db::domain::Domain;
        let clinical_db = testkit::db().await.expect("testkit database");
        let party_db = testkit::db().await.expect("testkit database");
        let pools = DomainPools {
            clinical: crate::db::domain_pool_from(&clinical_db.pool(), Domain::Clinical),
            party: crate::db::domain_pool_from(&party_db.pool(), Domain::Party),
            audit: crate::db::domain_pool_from(&clinical_db.pool(), Domain::Audit),
        };
        let svc = Arc::new(FerroEhrService::new(&pools));
        svc.prepare_fences().await.expect("the fences prepare");
        let copier = svc.spawn_fence_copier();
        let member = uuid::Uuid::now_v7();
        sqlx::query("INSERT INTO binding_membership (group_id, member_id) VALUES ($1, $2)")
            .bind(uuid::Uuid::now_v7())
            .bind(member)
            .execute(&pools.party)
            .await
            .expect("a change no request answered");
        crate::party_binding::fence::changed();
        let key = svc
            .grants
            .load_fence()
            .await
            .expect("the key")
            .key
            .digest(member);
        let raised = tokio::time::timeout(super::SAFETY / 6, async {
            loop {
                let fence: Option<i64> =
                    sqlx::query_scalar("SELECT revision FROM access_fence WHERE key = $1")
                        .bind(key)
                        .fetch_optional(&pools.clinical)
                        .await
                        .expect("the fence");
                if fence.is_some() {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await;
        copier.abort();
        assert!(raised.is_ok(), "the woken copier copied the fence");
    }
}
