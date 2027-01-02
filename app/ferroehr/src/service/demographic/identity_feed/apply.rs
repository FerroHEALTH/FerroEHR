// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The apply of stored ITI-93 messages: one at a time, in arrival order, by
//! one replica under a lease, each as one demographic CONTRIBUTION.
//!
//! The applier claims the oldest message still to apply with a lease, locks
//! its row, and in that one transaction commits the contribution, records
//! the merges and bindings, lifts the message's splits and marks it applied,
//! so a crash at any point leaves it to apply again and a message applies
//! once. The contribution is committed as the feed's client: under its policy
//! grants and with its committer, so the commit checks hold it to what that
//! client may write. A message that cannot be applied as its content states
//! is refused, keeps its splits, and is logged; the next one applies. No
//! specification governs the apply: our own design (PMIR 1.6.0
//! §2:3.93.4.1.3).

pub(super) mod parts;
mod stopped;
mod work;

use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::holders::Holders;
use super::plan::Resolved;
use super::read_back::ReadBackError;
use super::receive::{Origin, identities};
use super::shared::Look;
use super::subscribe::Subscription;
use super::{ChangeKind, FeedEvent, FeedSender, Refusal, standing};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::party_binding::grants::capabilities::{Actor, with_capabilities};
use crate::party_binding::protect::fed::{Fed, feeding};
use crate::policy_register::listen::Listened;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::system_log::event::EventActionCode;
use crate::versioning::audit::change_type;
use crate::versioning::change::{self, Change};
use crate::versioning::committer::{CommitterIdentity, with_committer};
use work::Work;

/// How long a claim holds a message before another replica may take it.
const LEASE_SECONDS: f64 = 60.0;

/// The longest the applier waits between two looks at the queue.
pub(super) const IDLE: Duration = Duration::from_secs(10);

/// The transaction-level advisory lock an apply holds, and an operator's
/// retry takes, so the two never interleave ("pmia" in ASCII).
pub(crate) const APPLY_LOCK: i64 = 0x706d_6961;

/// What one turn of the applier did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// The message was applied.
    Applied(String),
    /// The message was refused and keeps its splits.
    Refused(String, Refusal),
}

/// What became of the message a turn claimed.
enum Step {
    /// It was applied or refused; `None` when none was due.
    Done(Option<Applied>),
    /// It waits in parts, or is refused as an earlier release did: the next one is due.
    Next,
}

/// Why a message did not apply on this turn.
#[derive(Debug, thiserror::Error)]
pub(super) enum ApplyError {
    /// It cannot be applied as it states.
    #[error(transparent)]
    Refused(Refusal),
    /// The database refused its commit, with this SQLSTATE; it is tried again a few times.
    #[error("the database refused its commit")]
    Stopped(#[source] Box<ServiceError>, String),
    /// The store stopped it; it applies on a later turn.
    #[error(transparent)]
    Transient(ServiceError),
}

impl From<StorageError> for ApplyError {
    fn from(error: StorageError) -> Self {
        Self::from(ServiceError::from(error))
    }
}

impl From<sqlx::Error> for ApplyError {
    fn from(error: sqlx::Error) -> Self {
        Self::from(StorageError::from(error))
    }
}

impl From<Resolved> for ApplyError {
    fn from(error: Resolved) -> Self {
        match error {
            Resolved::Storage(error) => error.into(),
            Resolved::Refused(refusal) => Self::Refused(refusal),
        }
    }
}

impl From<ServiceError> for ApplyError {
    fn from(error: ServiceError) -> Self {
        if let Some(sqlstate) = stopped::sqlstate(&error) {
            return Self::Stopped(Box::new(error), sqlstate);
        }
        match error {
            ServiceError::Storage(_)
            | ServiceError::Database(_)
            | ServiceError::Acquire(_)
            | ServiceError::VersionConflict(_) => Self::Transient(error),
            other => {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&other),
                    "the contribution of an ITI-93 message is refused by the commit checks"
                );
                Self::Refused(Refusal::Commit)
            }
        }
    }
}

impl From<ReadBackError> for ApplyError {
    fn from(error: ReadBackError) -> Self {
        match error {
            ReadBackError::Registry(error) => Self::Transient(ServiceError::internal(
                "asking the Patient Identity Registry whether an ITI-93 message still holds",
                error,
            )),
            ReadBackError::Service(error) => error.into(),
        }
    }
}

/// A `pmir_message` row as a claim reads it.
type ClaimRow = (
    String,
    i64,
    i32,
    String,
    String,
    String,
    sqlx::types::Json<Vec<FeedEvent>>,
    jiff_sqlx::Timestamp,
    Option<String>,
    Option<Uuid>,
    Option<String>,
);

/// A message claimed for apply.
#[derive(Debug, Clone)]
pub(super) struct Claimed {
    /// Its `MessageHeader.id`.
    pub(super) message_id: String,
    sequence: i64,
    /// How many attempts ended before this one.
    attempts: i32,
    /// Why an earlier release refused it, when the upgrade put it back.
    before: Option<String>,
    /// Whether it was found by reading back.
    read_back: bool,
    /// The [`super::waiting::Wait`] an administrator approved with it, and the digest of
    /// what they were shown.
    pub(super) approves: Option<(Uuid, String)>,
    sender: FeedSender,
    /// Its changes, in history order.
    pub(super) events: Vec<FeedEvent>,
    /// Whose the Registry says the identifiers are it was asked about.
    holders: Holders,
    /// When it was claimed, by the clock of the store.
    at: jiff_sqlx::Timestamp,
}

impl Claimed {
    /// What the contribution it makes is described as.
    fn description(&self) -> String {
        if self.approves.is_some() {
            format!(
                "An administrator's approval of what the Patient Identity Registry said: {}",
                self.message_id
            )
        } else if self.read_back {
            format!(
                "Found by reading back from the Patient Identity Registry (ITI-78): {}",
                self.message_id
            )
        } else {
            format!(
                "PMIR ITI-93 message {} from the Patient Identity Registry",
                self.message_id
            )
        }
    }

    /// Whether it names the patients the Registry had no answer for.
    fn names_unanswered(&self) -> bool {
        let mut events = self.events.iter();
        events.any(|event| event.kind == ChangeKind::Unanswered)
    }

    /// Whether it was refused before and applies what it said then, once more.
    fn is_retried(&self) -> bool {
        self.attempts > 0 && !self.names_unanswered()
    }

    /// Whether an operator retries the patients the Registry had no answer for.
    fn reads_again(&self) -> bool {
        self.attempts > 0 && self.names_unanswered()
    }
}

impl FerroEhrService {
    /// Spawns the applier of this replica, `replica`, which applies the
    /// stored messages as they arrive, asking `registry` whether each still
    /// holds, and the two who ask `registry` about numbers; whether it did. None of them
    /// starts while the store misses patient numbers, which each of them reads (#8881).
    #[must_use]
    pub fn spawn_pmir_applier(self: &Arc<Self>, replica: Uuid, registry: Subscription) -> bool {
        if self.grants.missing_numbers().is_some() {
            return false;
        }
        tokio::spawn(super::ask::asker(Arc::clone(self), registry.clone()));
        tokio::spawn(super::closed::asker(Arc::clone(self), registry.clone()));
        tokio::spawn(super::left_out::asker(Arc::clone(self), registry.clone()));
        tokio::spawn(applier(Arc::clone(self), replica, registry));
        true
    }

    /// Claims the oldest stored message still to apply for `replica` and
    /// applies it as far as `registry` states it still; `None` when none is due or
    /// another replica holds it.
    ///
    /// # Errors
    /// [`ServiceError`] when the store or the Registry does not answer or a concurrent
    /// write stops the apply; the message applies on a later turn.
    pub async fn pmir_apply_next(
        &self,
        replica: Uuid,
        registry: &Subscription,
    ) -> Result<Option<Applied>, ServiceError> {
        loop {
            if let Step::Done(applied) = self.step(replica, registry).await? {
                return Ok(applied);
            }
        }
    }

    /// Claims the oldest message still to apply and applies or refuses it, or takes it
    /// apart. The future's type is erased, since the compiler cannot tell of the whole
    /// applier's that it is `Send`.
    ///
    /// # Errors
    /// Those of [`Self::pmir_apply_next`].
    fn step<'a>(
        &'a self,
        replica: Uuid,
        registry: &'a Subscription,
    ) -> Pin<Box<dyn Future<Output = Result<Step, ServiceError>> + Send + 'a>> {
        Box::pin(self.copying_fences(async move {
            let Some(message) = self.claim(replica).await? else {
                return Ok(Step::Done(None));
            };
            if message.is_retried() && self.is_overtaken(&message).await? {
                if self.take_apart(&message).await? {
                    return Ok(Step::Next);
                }
                // NOTE: our own design (#8857), the upgrade puts a contested message back without
                // its reason.
                let before = message.before.as_deref();
                let before = before.unwrap_or(Refusal::Contested.code());
                self.refuse(&message.message_id, before).await?;
                return Ok(Step::Next);
            }
            // NOTE: our own design (#8840), a message the upgrade put back was read by a release that
            // knew no pseudonym in question: what it says of one is held before it is applied.
            if message.attempts > 0
                && let Err(error) = self.hold_again(&message).await
            {
                self.release(&message.message_id).await?;
                return Err(error);
            }
            if let Err(error) = self.grants.confirm().await {
                self.release(&message.message_id).await?;
                return Err(ServiceError::exception(format!(
                    "the policy grants could not be read: {error}"
                )));
            }
            // An approval is compared with who reaches the records under the policy in force.
            if message.approves.is_some()
                && let Err(error) = self.confirm_policy(false, true).await
            {
                self.release(&message.message_id).await?;
                return Err(error);
            }
            let sender = &message.sender;
            let capabilities = Arc::new(self.grants.capabilities(
                Actor::Client {
                    issuer: &sender.issuer,
                    client_id: &sender.client_id,
                },
                jiff::Timestamp::now(),
            ));
            let committer = CommitterIdentity {
                subject: sender.client_id.clone(),
                id_type: "oauth2",
                issuer: Some(sender.issuer.clone()),
                local_issuer: self.basic_issuer().into(),
                client: Some(sender.client_id.clone()),
                person: false,
                party: None,
                representative: false,
                bound: None,
                system: true,
                agent: capabilities.client().map(|client| client.party),
                external: None,
            };
            let applied = Box::pin(with_committer(
                Some(committer),
                with_capabilities(
                    capabilities,
                    Box::pin(self.apply_confirmed(&message, registry)),
                ),
            ))
            .await;
            match applied {
                Ok(()) => Ok(Step::Done(Some(Applied::Applied(message.message_id)))),
                Err(ApplyError::Refused(refusal)) => self.give_way(message, refusal).await,
                Err(ApplyError::Stopped(error, sqlstate)) => {
                    if self.count_stopped(&message.message_id, &sqlstate).await? {
                        self.give_way(message, Refusal::Commit).await
                    } else {
                        Err(*error)
                    }
                }
                Err(ApplyError::Transient(error)) => {
                    self.release(&message.message_id).await?;
                    Err(error)
                }
            }
        }))
    }

    /// Takes `message` apart, which was refused for `refusal`, or else marks it refused.
    async fn give_way(&self, message: Claimed, refusal: Refusal) -> Result<Step, ServiceError> {
        if self.take_apart(&message).await? {
            return Ok(Step::Next);
        }
        self.refuse(&message.message_id, refusal.code()).await?;
        Ok(Step::Done(Some(Applied::Refused(
            message.message_id,
            refusal,
        ))))
    }

    /// Takes the lease on the oldest message still to apply.
    async fn claim(&self, replica: Uuid) -> Result<Option<Claimed>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        let row: Option<ClaimRow> = sqlx::query_as(
            "UPDATE pmir_message m SET leased_by = $1, \
                     leased_until = now() + make_interval(secs => $2) \
                 WHERE m.message_id = (SELECT message_id FROM pmir_message \
                     WHERE state = 'received' ORDER BY sequence, part LIMIT 1) \
                   AND (m.leased_until IS NULL OR m.leased_until < now() OR m.leased_by = $1) \
                 RETURNING m.message_id, m.sequence, m.attempts, m.origin, m.issuer, m.client_id, m.events, \
                   now(), m.reason, m.approves, m.approved_digest",
        )
        .bind(replica)
        .bind(LEASE_SECONDS)
        .fetch_optional(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        Ok(row.map(
            |(
                message_id,
                sequence,
                attempts,
                origin,
                issuer,
                client_id,
                events,
                at,
                before,
                approves,
                digest,
            )| {
                Claimed {
                    approves: approves.zip(digest),
                    message_id,
                    sequence,
                    attempts,
                    before,
                    read_back: origin == Origin::ReadBack.code(),
                    sender: FeedSender { issuer, client_id },
                    events: events.0,
                    holders: Holders::default(),
                    at,
                }
            },
        ))
    }

    /// Holds again what `message` splits and says of a pseudonym in question.
    async fn hold_again(&self, message: &Claimed) -> Result<(), ServiceError> {
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        sqlx::query("SELECT pg_advisory_xact_lock_shared($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await
            .map_err(StorageError::from)?;
        Self::withhold_splits(&mut tx, &message.message_id, &message.events).await?;
        self.commit_act_recorded(tx, Vec::new()).await
    }

    /// Gives up the lease on `message_id`, so any replica takes it again.
    async fn release(&self, message_id: &str) -> Result<(), ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        sqlx::query(
            "UPDATE pmir_message SET leased_by = NULL, leased_until = NULL WHERE message_id = $1",
        )
        .bind(message_id)
        .execute(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        Ok(())
    }

    /// Marks `message_id` refused for `reason`; its splits stay.
    async fn refuse(&self, message_id: &str, reason: &str) -> Result<(), ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        sqlx::query(
            "UPDATE pmir_message SET state = 'refused', reason = $2, refused_at = now(), \
             attempts = attempts + 1, leased_by = NULL, leased_until = NULL \
             WHERE message_id = $1 AND state = 'received'",
        )
        .bind(message_id)
        .bind(reason)
        .execute(&mut *conn)
        .await
        .map_err(StorageError::from)?;
        tracing::error!(
            message_id,
            reason,
            "an ITI-93 message is refused: what it splits stays unresolved until it is settled"
        );
        self.pmir_refused_count().await?;
        Ok(())
    }

    /// Withholds what the messages stored after `message` split off, now that
    /// its merges stand: at their receipt there was no merge to split.
    async fn withhold_waiting(
        tx: &mut sqlx::PgConnection,
        message: &Claimed,
    ) -> Result<(), ApplyError> {
        let merged: Vec<&str> = message
            .events
            .iter()
            .filter(|event| event.kind == ChangeKind::Merge)
            .map(|event| event.id.as_str())
            .collect();
        if merged.is_empty() {
            return Ok(());
        }
        let waiting: Vec<(String, sqlx::types::Json<Vec<FeedEvent>>)> = sqlx::query_as(
            "SELECT message_id, events FROM pmir_message \
             WHERE state IN ('received', 'refused') AND sequence > $1 AND identities && $2 \
             ORDER BY sequence",
        )
        .bind(message.sequence)
        .bind(&merged)
        .fetch_all(&mut *tx)
        .await?;
        for (message_id, events) in waiting {
            Self::withhold_splits(tx, &message_id, &events.0).await?;
        }
        Ok(())
    }

    /// Applies what `registry` states `message` still tells.
    async fn apply_confirmed(
        &self,
        message: &Claimed,
        registry: &Subscription,
    ) -> Result<(), ApplyError> {
        let confirmed = match message.approves {
            Some(_) => self.pmir_approval_states(registry, &message.events).await?,
            None => self.pmir_confirmed(registry, &message.events).await?,
        };
        let Some((events, holders)) = confirmed else {
            return Err(ApplyError::Refused(Refusal::Unanswered));
        };
        let mut concerned = identities(&message.events);
        concerned.extend(identities(&events));
        let confirmed = Claimed {
            events,
            holders,
            ..message.clone()
        };
        self.apply_message(&confirmed, &message.events, &concerned)
            .await
    }

    /// Holds that every earlier message is settled, and that none about an identity of
    /// `concerned` was applied since `message` was claimed.
    ///
    /// # Errors
    /// [`ApplyError::Transient`] when one is not: the message applies on a later turn.
    async fn in_turn(
        tx: &mut sqlx::PgConnection,
        message: &Claimed,
        concerned: &[String],
    ) -> Result<(), ApplyError> {
        let earlier: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pmir_message WHERE state = 'received' AND sequence < $1)",
        )
        .bind(message.sequence)
        .fetch_one(&mut *tx)
        .await?;
        if earlier {
            return Err(ApplyError::Transient(ServiceError::exception(
                "an earlier ITI-93 message is still to apply".to_owned(),
            )));
        }
        // NOTE: our own design (#8392), a message an operator retried may have been applied since this
        // one was claimed, with a newer answer of the Registry than this one has.
        let overtaken: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pmir_message WHERE state = 'applied' \
               AND identities && $1 AND settled_at >= $2)",
        )
        .bind(concerned)
        .bind(message.at)
        .fetch_one(&mut *tx)
        .await?;
        if overtaken {
            return Err(ApplyError::Transient(ServiceError::exception(
                "another ITI-93 message about the same patients was applied meanwhile".to_owned(),
            )));
        }
        Ok(())
    }

    /// Applies `message`, received as `told`, in one transaction, unless another one about an identity of
    /// `concerned` was applied since it was claimed.
    async fn apply_message(
        &self,
        message: &Claimed,
        told: &[FeedEvent],
        concerned: &[String],
    ) -> Result<(), ApplyError> {
        // NOTE: our own design (#8840), a restriction of the patient an answer names is in
        // force on the record before the message opens it by their number (GDPR Art. 18).
        if self.has_a_question(concerned).await? {
            Box::pin(self.settle_records_in_doubt()).await?;
        }
        let mut conn = self
            .recorded_conn(&self.demographic_pool)
            .await
            .map_err(ServiceError::from)?;
        let mut tx = conn.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(APPLY_LOCK)
            .execute(&mut *tx)
            .await?;
        let state: Option<String> =
            sqlx::query_scalar("SELECT state FROM pmir_message WHERE message_id = $1 FOR UPDATE")
                .bind(&message.message_id)
                .fetch_optional(&mut *tx)
                .await?;
        if state.as_deref() != Some("received") {
            return Ok(());
        }
        Self::in_turn(&mut tx, message, concerned).await?;
        let path = self
            .binding
            .patient_identifier_path()
            .map_or_default(|(_, path)| path.to_owned());
        let mut work = Work::new(self, message, path);
        // A number a survivor is stated without is kept for its patient before it can move away.
        super::left_out::put_in_question(&mut tx, &message.events).await?;
        // NOTE: our own design (#8342), an operator who retries the patients without an answer has
        // changed something at the Registry, so every tied patient is read back again.
        if message.reads_again() {
            standing::read_again(&mut tx).await?;
        } else {
            work.work_in(&mut tx, told).await?;
        }
        let withheld = work.withheld();
        let undid = work.undid();
        let untouched = work.untouched();
        let left_out = work.left_out();
        let fed = work.fed();
        let changes = work.changes().await?;
        if !changes.is_empty() {
            self.commit_changes(&mut tx, message, (changes, fed))
                .await?;
        }
        let mut holders: Vec<Uuid> = sqlx::query_scalar(
            "DELETE FROM pmir_suppression WHERE message_id = $1 AND holder_id <> ALL ($2) \
             RETURNING holder_id",
        )
        .bind(&message.message_id)
        .bind(&untouched)
        .fetch_all(&mut *tx)
        .await?;
        holders.extend(withheld);
        crate::party_binding::grants::caller::store::finish(&mut tx, holders).await?;
        Self::withhold_waiting(&mut tx, message).await?;
        // A merge that waits since this message has the numbers it leaves out.
        super::left_out::put_in_question(&mut tx, &message.events).await?;
        // NOTE: our own design (#8857), a number on a PERSON the feed did not make is for an
        // operator, so the message stays with them and what else it says holds already.
        let whole = untouched.is_empty() && left_out.is_empty();
        if whole {
            Self::done(&mut tx, message).await?;
        } else {
            Self::leave_out(&mut tx, message, &left_out).await?;
        }
        let record = self.party_record(
            EventActionCode::Update,
            format!("{}:{}", super::operator::OBJECT, message.message_id),
            None,
        );
        self.commit_act_recorded(tx, vec![record]).await?;
        tracing::info!(
            changes = message.events.len(),
            whole,
            "an ITI-93 message is applied"
        );
        drop(conn);
        if undid {
            self.mark_undone_by(&message.message_id).await;
        }
        self.settle_doubt_after().await;
        match (whole, left_out.is_empty()) {
            (true, _) => Ok(()),
            (false, false) => Err(ApplyError::Refused(Refusal::ProtectedPerson)),
            (false, true) => Err(ApplyError::Refused(Refusal::Contested)),
        }
    }

    /// Commits `changes` as the contribution `message` makes, which may write `fed` on a
    /// protected `PERSON`.
    async fn commit_changes(
        &self,
        tx: &mut sqlx::PgConnection,
        message: &Claimed,
        (changes, fed): (Vec<Change>, Fed),
    ) -> Result<(), ApplyError> {
        let description = message.description();
        let audit = self.audit_composed(change_type::MODIFICATION, &description);
        let creation = self.audit_composed(change_type::CREATION, &description);
        let changes = changes
            .into_iter()
            .map(|change| match change {
                Change::Create { .. } => (creation.clone(), change),
                _ => (audit.clone(), change),
            })
            .collect();
        feeding(
            fed,
            change::commit_contribution(
                &mut *tx,
                None,
                None,
                &audit,
                (changes, &change::set::Listed::default()),
                (Vec::new(), None),
                &self.signing_ctx(),
            ),
        )
        .await?;
        Ok(())
    }

    /// Notes on `message`, which stays with an operator, the kinds `left_out` of what it
    /// says.
    async fn leave_out(
        tx: &mut sqlx::PgConnection,
        message: &Claimed,
        left_out: &[&str],
    ) -> Result<(), ApplyError> {
        sqlx::query("UPDATE pmir_message SET left_out = $2 WHERE message_id = $1")
            .bind(&message.message_id)
            .bind(left_out)
            .execute(&mut *tx)
            .await?;
        Ok(())
    }

    /// Marks `message` applied, which keeps nothing of what it said.
    async fn done(tx: &mut sqlx::PgConnection, message: &Claimed) -> Result<(), ApplyError> {
        sqlx::query(
            "UPDATE pmir_message SET state = 'applied', events = NULL, reason = NULL, settled_at = now(), \
             attempts = attempts + 1, leased_by = NULL, leased_until = NULL \
             WHERE message_id = $1",
        )
        .bind(&message.message_id)
        .execute(&mut *tx)
        .await?;
        Ok(())
    }
}

impl FerroEhrService {
    /// The listener whose notifications wake this replica's ITI-93 applier.
    #[must_use]
    pub fn pmir_listened(&self) -> &Arc<Listened> {
        &self.pmir_listened
    }
}

/// The applier of one replica: woken by a stored message's notification on
/// [`FerroEhrService::pmir_listened`], and at least every [`IDLE`].
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel; it ends when the runtime \
              drops it, and `-> !` cannot be spawned on stable"
)]
async fn applier(service: Arc<FerroEhrService>, replica: Uuid, registry: Subscription) {
    let listened = Arc::clone(service.pmir_listened());
    let mut look = Look::default();
    loop {
        // NOTE: our own design (#5845), the count is taken before the queue is read, so a
        // message stored while this turn runs wakes the next wait at once.
        let seen = listened.notifications();
        loop {
            if let Err(error) = service
                .pmir_close_shared(&mut look, Instant::now(), &registry)
                .await
            {
                tracing::warn!(
                    error = %crate::error::ErrorChain::new(&error),
                    "whether two patients are bound to one PERSON could not be read, or such a \
                     PERSON not be closed; it is tried again"
                );
            }
            match Box::pin(service.pmir_apply_next(replica, &registry)).await {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(
                        error = %crate::error::ErrorChain::new(&error),
                        "an ITI-93 message did not apply; it is tried again"
                    );
                    break;
                }
            }
        }
        if let Err(error) = Box::pin(service.pmir_read_answered(&registry)).await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "a patient a person answered about could not be read back; it is tried again"
            );
        }
        if let Err(error) = Box::pin(service.pmir_give_numbers(&registry)).await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "a patient left alone with a number could not be read back; it is tried again"
            );
        }
        if let Err(error) = Box::pin(service.pmir_ask_open_claims(&registry)).await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "who waits for another patient's number could not be looked into; it is tried again"
            );
        }
        if let Err(error) = service.pmir_standing().await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "whether the PMIR feed is whole could not be read"
            );
        }
        if let Err(error) = service.undone_merges_open().await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the undone merges could not be looked into; they are looked into again"
            );
        }
        service.settle_doubt_after().await;
        if let Err(error) = service.pmir_refused_count().await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "the refused ITI-93 messages could not be counted"
            );
        }
        if let Err(error) = service.pmir_waiting_count().await {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "what waits for an administrator could not be counted"
            );
        }
        let _woken = listened.notified_after(seen, IDLE).await;
    }
}
