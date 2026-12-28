// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one commit choke point of a request-scoped write, and the durable
//! reservation of its audit records (#5762).
//!
//! The audit domain lives apart from the clinical and party domains
//! (`DeploymentGap::SharedCluster`), so a write's records cannot join the
//! write's own transaction. [`FerroEhrService::commit_recorded`] writes them
//! first, into the audit intake held under a reservation id, then inserts
//! the id into the write's domain (`audit_reservation`) in the write's own
//! transaction, and commits. Once the response is built the adapter hands the
//! committed reservations to the chainer ([`FerroEhrService::confirm_reserved`]),
//! whose next round releases their records inside its own transaction, so a
//! write costs two commits. A process that died before that round leaves the
//! reservation, which the reconciler of any replica resolves
//! (`sender::reconciler`): the write committed, so its records are released,
//! exactly as written, once; a reservation that never committed discards
//! them; a spent one is removed. This is the durable reservation of
//! the draft's recording rule 3 (`docs/specifications/access-log`, semantics §Recording); no openEHR spec governs it: our own
//! design.
//!
//! A COMPOSITION write and a CONTRIBUTION of COMPOSITION members, which
//! commit in one guarded statement, write their records first
//! ([`FerroEhrService::hold_records`]) and let that statement insert the
//! reservation beside their rows, so the write costs no transaction of its
//! own; a statement that writes nothing discards them at once (#6256).
//!
//! Where the audit store shares the clinical database and the clinical role
//! may insert access-log entries, a clinical write whose records are entries
//! alone and that commits a guarded statement writes them in that statement
//! instead, beside its CONTRIBUTION, so the write and its record commit by
//! one commit and no reservation is taken (#7557); a deployment with the
//! audit store in another database keeps the reservation.
//!
//! A recorded write takes its connections in one fixed order (#5964): the
//! audit connection its records are written on first ([`RecordedConn`]), then
//! the connection of its own domain, so its transaction never waits for the
//! audit pool and no two requests wait for each other across the pools
//! (`crate::db::acquire` refuses the other order in a debug build). A write
//! whose statement writes its own entries takes no audit connection unless
//! its records turn out to need one; it then gives its domain's connection
//! back and takes both in that order (#7743).

use std::ops::{Deref, DerefMut};

use sqlx::postgres::PgConnection;
use sqlx::{Connection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::event::AuditEvent;
use super::recorder::{Reserved, WriteFacts, WriteRecorder};
use super::sender::inline::{Inline, Recorded};
use crate::db::acquire::{AcquireError, Checkout, acquire};
use crate::error::ServiceError;
use crate::error::refusal::Refusal;
use crate::service::FerroEhrService;

/// The EHR a write creates and the subject its statement gives it, which
/// the write's records name with no lookup and no memo before it commits.
pub(crate) type Created = (String, Option<super::sender::ResolvedSubject>);

/// The connections of a recorded write: the audit connection its records
/// are written on, taken first while the audit trail is on, and the
/// connection of the write's own domain. It derefs to the domain's
/// connection.
#[derive(Debug)]
pub(crate) struct RecordedConn {
    audit: Option<Checkout>,
    /// The domain's connection, absent only inside [`Self::take_audit`].
    conn: Option<Checkout>,
    /// Whether `conn` serves the clinical domain, whose writes check the
    /// access fences before they commit (#6851).
    clinical: bool,
    /// The pool of `conn` while the write leaves its audit connection until
    /// its records need one ([`FerroEhrService::guarded_conn`]).
    deferred: Option<PgPool>,
}

impl RecordedConn {
    /// Opens the write's transaction on the domain's connection.
    ///
    /// # Errors
    /// The database error of a failed `BEGIN`.
    pub(crate) async fn begin(&mut self) -> Result<RecordedTx<'_>, sqlx::Error> {
        let clinical = self.clinical;
        let (audit, conn) = self.both();
        Ok(RecordedTx {
            tx: conn.begin().await?,
            audit,
            clinical,
        })
    }

    /// The audit connection, if taken, and the domain's.
    fn both(&mut self) -> (Option<&mut PgConnection>, &mut PgConnection) {
        let Self { audit, conn, .. } = self;
        (audit.as_deref_mut(), domain_mut(conn))
    }

    /// The audit connection of the audit pool `pool`, taken now when the
    /// write left it for later: the domain's connection goes back to the
    /// request first and is taken again after it, so the pools are taken
    /// audit first, as [`crate::db::acquire`] requires (#5964, #7743).
    ///
    /// # Errors
    /// [`AcquireError`] when either pool fails.
    async fn take_audit(
        &mut self,
        pool: &PgPool,
    ) -> Result<Option<&mut PgConnection>, AcquireError> {
        if let Some(domain) = self.deferred.take() {
            drop(self.conn.take());
            let audit = acquire(pool).await;
            self.conn = Some(acquire(&domain).await?);
            self.audit = Some(audit?);
        }
        Ok(self.audit.as_deref_mut())
    }
}

/// The domain's connection `conn` of a [`RecordedConn`].
#[expect(
    clippy::expect_used,
    reason = "only `RecordedConn::take_audit` takes the connection out, and it puts one back \
              before it returns, or returns an error its caller answers with"
)]
fn domain_mut(conn: &mut Option<Checkout>) -> &mut PgConnection {
    conn.as_deref_mut()
        .expect("the domain's connection should be held outside `take_audit`")
}

impl Deref for RecordedConn {
    type Target = PgConnection;

    #[expect(
        clippy::expect_used,
        reason = "only `RecordedConn::take_audit` takes the connection out, and it puts one back \
                  before it returns, or returns an error its caller answers with"
    )]
    fn deref(&self) -> &PgConnection {
        self.conn
            .as_deref()
            .expect("the domain's connection should be held outside `take_audit`")
    }
}

impl DerefMut for RecordedConn {
    fn deref_mut(&mut self) -> &mut PgConnection {
        domain_mut(&mut self.conn)
    }
}

/// The transaction of a recorded write, with the audit connection
/// [`FerroEhrService::commit_recorded`] writes its records on. It derefs to
/// the transaction's connection.
#[derive(Debug)]
pub(crate) struct RecordedTx<'c> {
    tx: Transaction<'c, Postgres>,
    audit: Option<&'c mut PgConnection>,
    clinical: bool,
}

impl RecordedTx<'_> {
    /// Rolls the write back; its records were never written.
    ///
    /// # Errors
    /// The database error of a failed `ROLLBACK`.
    pub(crate) async fn rollback(self) -> Result<(), sqlx::Error> {
        self.tx.rollback().await
    }
}

impl Deref for RecordedTx<'_> {
    type Target = PgConnection;

    fn deref(&self) -> &PgConnection {
        &self.tx
    }
}

impl DerefMut for RecordedTx<'_> {
    fn deref_mut(&mut self) -> &mut PgConnection {
        &mut self.tx
    }
}

/// The records a write holds under its reservation before its statement
/// ([`FerroEhrService::hold_records`]), or the entries its statement writes
/// itself.
#[derive(Debug)]
pub(crate) struct Held {
    /// The reservation the write's statement inserts beside its rows.
    reservation: Uuid,
    /// Whether the request's operation record is among the records.
    built: bool,
    /// The act's own records among them, handed back if the write fails.
    deferred: Vec<AuditEvent>,
    /// The entries the write's statement writes beside its CONTRIBUTION,
    /// which no reservation holds (#7557).
    inline: Option<Inline>,
}

/// How a write's guarded statement takes its records: the reservation it
/// inserts beside its rows (#5762), or the access-log entries it writes
/// beside its CONTRIBUTION (#7557), or neither when none are due.
#[derive(Debug, Clone, Default)]
pub(crate) struct Recording {
    /// The reservation of the records the write holds.
    pub(crate) reservation: Option<Uuid>,
    /// The entries the statement writes itself.
    pub(crate) intake: Option<std::sync::Arc<crate::access_log::intake::beside::BesideIntake>>,
}

impl Held {
    /// How the write's statement takes these records.
    pub(crate) fn recording(&self) -> Recording {
        #[cfg(feature = "fhir")]
        if let Some(inline) = &self.inline {
            return Recording {
                reservation: None,
                intake: Some(inline.beside()),
            };
        }
        Recording {
            reservation: Some(self.reservation),
            intake: None,
        }
    }
}

/// The database a connection reaches, and whether its role may insert
/// access-log entries there.
const WHERE_SQL: &str = "SELECT s.system_identifier::text, current_database()::text, \
     COALESCE(has_table_privilege(to_regclass('audit.access_log_entry'), 'INSERT'), false) \
     FROM pg_control_system() s";

/// Whether `pool` serves the clinical domain.
fn clinical(pool: &PgPool) -> bool {
    crate::db::pool_name::name_of(pool)
        == Some(crate::db::pool_name::PoolName::Domain(
            crate::db::domain::Domain::Clinical,
        ))
}

/// The refusal of a write whose records could not be written.
fn unrecorded(unwritten: super::AuditError) -> ServiceError {
    ServiceError::Unrecorded(Refusal::new((), "audit trail unavailable").with_source(unwritten))
}

/// The statement that reserves a write's records in its own transaction;
/// the pool's search path names the domain's schema.
const RESERVE: &str = "INSERT INTO audit_reservation (id) VALUES ($1) ON CONFLICT (id) DO NOTHING";

/// Insert `reservation` into the write's domain on `conn`, for a write that
/// holds records and commits no guarded statement of its own (an identical
/// re-send the opt-in rule answers).
///
/// # Errors
/// The database error of the insert.
pub(crate) async fn reserve(conn: &mut PgConnection, reservation: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(RESERVE)
        .bind(reservation)
        .execute(conn)
        .await
        .map(drop)
}

/// Discard on `audit` the records held under `reservation`, whose write did
/// not commit. The write's answer stands when that fails, and the
/// reconciler discards them.
async fn discard_now(audit: &mut PgConnection, reservation: Uuid) {
    if let Err(error) = super::store::AuditStore::discard(audit, &[reservation]).await {
        tracing::warn!(
            %reservation,
            error = %crate::error::ErrorChain::new(&error),
            "the held records of a write that did not commit were not discarded; the reconciler \
             discards them"
        );
    }
}

impl FerroEhrService {
    /// The connections of a write on `pool` whose records
    /// [`Self::commit_recorded`] reserves: an audit connection first while
    /// the audit trail is on, then one of `pool`.
    ///
    /// # Errors
    /// [`AcquireError`] when either pool fails.
    pub(crate) async fn recorded_conn(&self, pool: &PgPool) -> Result<RecordedConn, AcquireError> {
        let audit = match self.audit.as_ref().filter(|sender| sender.enabled()) {
            Some(sender) => Some(acquire(&sender.store().pool).await?),
            None => None,
        };
        Ok(RecordedConn {
            audit,
            conn: Some(acquire(pool).await?),
            clinical: clinical(pool),
            deferred: None,
        })
    }

    /// The connections of a write on `pool` whose records
    /// [`Self::hold_records`] writes before its guarded statement: those of
    /// [`Self::recorded_conn`], save that a clinical write whose statement
    /// writes its access-log entries itself (#7557) takes the audit
    /// connection only once its records need one (#7743).
    ///
    /// # Errors
    /// [`AcquireError`] when the pool fails.
    pub(crate) async fn guarded_conn(&self, pool: &PgPool) -> Result<RecordedConn, AcquireError> {
        if !clinical(pool) || self.audit_inline.get() != Some(&true) {
            return self.recorded_conn(pool).await;
        }
        Ok(RecordedConn {
            audit: None,
            conn: Some(acquire(pool).await?),
            clinical: true,
            deferred: Some(pool.clone()),
        })
    }

    /// Runs `write` with `record`, a record of the act's own, held by its
    /// commit, so a stored write always has it and none is written after it.
    ///
    /// Outside a request no commit holds records, so it is written once `write`
    /// landed.
    ///
    /// # Errors
    /// The errors of `write`, whose record is then dropped, and outside a
    /// request [`ServiceError::Unrecorded`].
    pub(crate) async fn recorded_beside<T>(
        &self,
        record: AuditEvent,
        write: impl Future<Output = Result<T, ServiceError>>,
    ) -> Result<T, ServiceError> {
        let Some(recorder) = super::recorder::current().filter(|_| self.records_writes()) else {
            let written = write.await?;
            if self.audit_enabled() {
                Box::pin(self.record_access(record)).await?;
            }
            return Ok(written);
        };
        recorder.defer(vec![record]);
        let written = write.await;
        drop(recorder.take_deferred());
        written
    }

    /// Commit `tx`, the transaction of a request-scoped write in `domain`,
    /// with the write's audit records reserved: the operation record the
    /// request's recorder builds from `facts`, and `records`, the act's own
    /// records, each stamped with the caller.
    ///
    /// The records are written into the audit intake held under the
    /// request's reservation before the commit, and the reservation joins
    /// the commit, so a committed write always has its records. Outside a
    /// request's recorder the reservation is confirmed at once. A clinical
    /// write first checks the access fences of its decision
    /// ([`FerroEhrService::fence_hold`]).
    ///
    /// # Errors
    /// [`ServiceError::Unrecorded`] when the records cannot be written,
    /// `access-refreshing` when a fence refuses the write, and the database
    /// error of a failed reservation or commit; nothing is committed then.
    pub(crate) async fn commit_recorded(
        &self,
        tx: RecordedTx<'_>,
        facts: &WriteFacts,
        records: Vec<AuditEvent>,
    ) -> Result<(), ServiceError> {
        let RecordedTx {
            mut tx,
            audit,
            clinical,
        } = tx;
        // NOTE: our own design (#6851), checked after the last write and before the commit, so a
        // withdrawal's answer waits for this transaction once it holds its transaction id.
        let fence = if clinical {
            self.fence_to_check().await?
        } else {
            None
        };
        let (Some(sender), Some(audit)) =
            (self.audit.as_ref().filter(|sender| sender.enabled()), audit)
        else {
            self.fence_hold(&mut tx, fence.as_ref()).await?;
            tx.commit().await?;
            return Ok(());
        };
        let recorder = super::recorder::current();
        let mut events = recorder
            .as_ref()
            .map_or_default(|recorder| recorder.records_for(facts));
        let built = !events.is_empty();
        let deferred = recorder
            .as_ref()
            .map_or_default(WriteRecorder::take_deferred);
        for mut record in records.into_iter().chain(deferred) {
            super::stamp_caller(&mut record);
            events.push(record);
        }
        if events.is_empty() {
            self.fence_hold(&mut tx, fence.as_ref()).await?;
            tx.commit().await?;
            return Ok(());
        }
        let unbuild = || {
            if let (Some(recorder), true) = (&recorder, built) {
                recorder.unbuild();
            }
        };
        let reservation = Uuid::now_v7();
        // NOTE: our own design (#7557), a write committed here has no guarded statement to carry
        // its entries, so they are held under its reservation.
        let writing = self.record_for(
            sender,
            (Some(&mut *audit), &mut tx, false),
            (events, None),
            reservation,
        );
        Box::pin(writing).await.inspect_err(|_| unbuild())?;
        let committed = async {
            let reserved = if let Some(held) = fence.as_ref() {
                crate::storage::version_repo::fence::reserve(&mut tx, reservation, held).await?
            } else {
                sqlx::query(RESERVE)
                    .bind(reservation)
                    .execute(&mut *tx)
                    .await?;
                true
            };
            if !reserved {
                self.forget_fence_if_rekeyed(&mut tx).await;
                return Ok(false);
            }
            tx.commit().await?;
            Ok::<bool, crate::storage::error::StorageError>(true)
        }
        .await;
        if !matches!(committed, Ok(true)) {
            unbuild();
            discard_now(audit, reservation).await;
            return Err(match committed {
                Err(error) => error.into(),
                Ok(_refused) => ServiceError::access_refreshing(),
            });
        }
        let reserved = Reserved { id: reservation };
        match &recorder {
            Some(recorder) => recorder.committed(reserved),
            None => self.confirm_reserved(&[reserved]),
        }
        Ok(())
    }

    /// Write the running request's operation record built from `facts`, with
    /// the act's deferred records, into the audit intake on `audit` under a
    /// fresh reservation, before the write's statement runs (#6256).
    ///
    /// The intake is durable when this returns, so the reservation the
    /// write's own statement inserts beside its rows can only commit after
    /// its records are (#5747, #5986). `clinical` is the write's connection,
    /// on which the record subjects not yet known are read; it holds no
    /// transaction. `None` when nothing is recorded: the audit trail is off,
    /// no adapter primed the request, or no record is due. The records of an
    /// EHR create name the subject `created` says its statement inserts,
    /// which nothing reads or memoizes before the create commits.
    ///
    /// # Errors
    /// [`ServiceError::Unrecorded`] when the records cannot be written, and
    /// the database error of the subjects' read; nothing is held then.
    pub(crate) async fn hold_records(
        &self,
        conn: &mut RecordedConn,
        (facts, created): (&WriteFacts, Option<&Created>),
    ) -> Result<Option<Held>, ServiceError> {
        let Some(sender) = self
            .audit
            .as_ref()
            .filter(|sender| sender.enabled() && (conn.audit.is_some() || conn.deferred.is_some()))
        else {
            return Ok(None);
        };
        let recorder = super::recorder::current();
        let mut events = recorder
            .as_ref()
            .map_or_default(|recorder| recorder.records_for(facts));
        let built = !events.is_empty();
        let deferred = recorder
            .as_ref()
            .map_or_default(WriteRecorder::take_deferred);
        events.extend(deferred.iter().cloned().map(|mut record| {
            super::stamp_caller(&mut record);
            record
        }));
        if events.is_empty() {
            return Ok(None);
        }
        let mut held = Held {
            reservation: Uuid::now_v7(),
            built,
            deferred,
            inline: None,
        };
        let clinical = conn.clinical;
        let (audit, own) = conn.both();
        let writing = self.record_for(
            sender,
            (audit, own, clinical),
            (events, created),
            held.reservation,
        );
        let outcome = match Box::pin(writing).await {
            Ok(Recorded::Unwritten(rendered)) => {
                Box::pin(Self::hold_rendered(
                    sender,
                    conn,
                    rendered,
                    held.reservation,
                ))
                .await
            }
            other => other,
        };
        match outcome {
            Ok(Recorded::Written(inline)) => held.inline = inline,
            Ok(Recorded::Unwritten(_)) => {}
            Err(unwritten) => {
                Self::unhold(&held);
                return Err(unwritten);
            }
        }
        Ok(Some(held))
    }

    /// Write `events` held under `reservation` on `audit`, or, for a write
    /// on `own`, a connection of the clinical domain when `clinical`, whose
    /// statement may write them ([`Self::inline_on`]), their values for it to
    /// write; the subjects they name are learned on `own` first
    /// ([`super::sender::AuditSender::learn_subjects`]). A write that took no
    /// audit connection gets back the records it must hold.
    ///
    /// # Errors
    /// [`ServiceError::Unrecorded`] when the records cannot be written, and
    /// the database error of the subjects' or the topology's read.
    async fn record_for(
        &self,
        sender: &super::sender::AuditSender,
        (mut audit, own, clinical): (Option<&mut PgConnection>, &mut PgConnection, bool),
        (events, created): (Vec<AuditEvent>, Option<&Created>),
        reservation: Uuid,
    ) -> Result<Recorded, ServiceError> {
        sender
            .learn_subjects(&mut *own, (&events, created.map(|(id, _)| id.as_str())))
            .await?;
        let inline = clinical && self.inline_on(audit.as_deref_mut(), own).await?;
        sender
            .record_or_inline(audit, (events, created), (reservation, inline))
            .await
            .map_err(unrecorded)
    }

    /// Hold `rendered` under `reservation` on the audit connection `conn`
    /// takes now, the write having left it for later
    /// ([`Self::guarded_conn`]).
    ///
    /// # Errors
    /// [`ServiceError::Unrecorded`] when the records cannot be written, and
    /// the failed acquire of either connection.
    async fn hold_rendered(
        sender: &super::sender::AuditSender,
        conn: &mut RecordedConn,
        rendered: super::sender::inline::Rendered,
        reservation: Uuid,
    ) -> Result<Recorded, ServiceError> {
        let audit = conn
            .take_audit(&sender.store().pool)
            .await?
            .ok_or_else(|| {
                ServiceError::exception("a write's records reached no audit connection")
            })?;
        sender
            .write_rendered(audit, rendered, reservation)
            .await
            .map_err(unrecorded)?;
        Ok(Recorded::Written(None))
    }

    /// Whether a clinical write's statement writes its access-log entries
    /// itself, read once on `audit` and `clinical` (#7557): where the audit
    /// store shares the clinical database and the clinical role may insert
    /// entries, one statement carries the write and its record, so one commit
    /// makes both durable; otherwise the records are held under a
    /// reservation. No specification governs it: our own design.
    ///
    /// # Errors
    /// The database error of either read.
    async fn inline_on(
        &self,
        audit: Option<&mut PgConnection>,
        clinical: &mut PgConnection,
    ) -> Result<bool, sqlx::Error> {
        if let Some(known) = self.audit_inline.get() {
            return Ok(*known);
        }
        // NOTE: our own design (#7743), only a write that knows the answer leaves its audit
        // connection, so one without it holds its records.
        let Some(audit) = audit else {
            return Ok(false);
        };
        self.audit_inline
            .get_or_try_init(|| async {
                let (cluster, database, _): (String, String, bool) =
                    sqlx::query_as(WHERE_SQL).fetch_one(&mut *audit).await?;
                let (own_cluster, own_database, inserts): (String, String, bool) =
                    sqlx::query_as(WHERE_SQL).fetch_one(&mut *clinical).await?;
                Ok::<bool, sqlx::Error>(
                    cfg!(feature = "fhir")
                        && inserts
                        && cluster == own_cluster
                        && database == own_database,
                )
            })
            .await
            .copied()
    }

    /// Forget what the intake writers learned the store holds, after a
    /// statement writing a write's entries was refused for a part or token
    /// the store no longer holds (#7557).
    #[cfg(feature = "fhir")]
    pub(crate) fn forget_intake(&self) {
        if let Some(sender) = self.audit.as_ref() {
            sender.forget_intake();
        }
    }

    /// Discard at once the records `held` holds, whose write did not commit:
    /// they record no access, and the request's next write or its adapter
    /// records them instead. A discard that fails leaves them to the
    /// reconciler, which discards a reservation that never committed.
    pub(crate) async fn discard_held(&self, conn: &mut RecordedConn, held: &Held) {
        Self::unhold(held);
        if held.inline.is_some() {
            return;
        }
        let Some(audit) = conn.audit.as_deref_mut() else {
            return;
        };
        discard_now(audit, held.reservation).await;
    }

    /// Hand `held`, whose write committed with its reservation, to the
    /// request's recorder, or confirm it at once outside a request; entries
    /// the write's transaction inserted are written, and the intake writers
    /// learn what they stored.
    pub(crate) fn written_held(&self, held: &mut Held) {
        if let Some(inline) = held.inline.take() {
            #[cfg(feature = "fhir")]
            {
                if let Some(sender) = self.audit.as_ref() {
                    sender.inline_committed(inline);
                }
                return;
            }
            #[cfg(not(feature = "fhir"))]
            match inline {}
        }
        let reserved = Reserved {
            id: held.reservation,
        };
        match super::recorder::current() {
            Some(recorder) => recorder.committed(reserved),
            None => self.confirm_reserved(&[reserved]),
        }
    }

    /// Hand the request's operation record and deferred records back to its
    /// recorder after their write did not commit.
    fn unhold(held: &Held) {
        if let Some(recorder) = super::recorder::current() {
            if held.built {
                recorder.unbuild();
            }
            if !held.deferred.is_empty() {
                recorder.defer(held.deferred.clone());
            }
        }
    }

    /// Whether a write of the running request has its audit records reserved
    /// at its commit: the audit trail is on and a protocol adapter primed the
    /// request's recorder.
    pub(crate) fn records_writes(&self) -> bool {
        self.audit
            .as_ref()
            .is_some_and(super::sender::AuditSender::enabled)
            && super::recorder::current().is_some()
    }

    /// Hand the reservations `reserved`, whose writes committed, to the
    /// chainer, whose next round releases their records in its own
    /// transaction; the spent reservations are left to the reconciler, which
    /// also releases the records of a process that stops first.
    pub fn confirm_reserved(&self, reserved: &[Reserved]) {
        let Some(sender) = self.audit.as_ref() else {
            return;
        };
        let ids: Vec<Uuid> = reserved.iter().map(|reserved| reserved.id).collect();
        sender.release_committed(&ids);
    }
}
