// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The commit-event outbox: the reader registry reconciled with the
//! change-feed grants, the cursor feed each reader pulls, and the retention
//! prune.
//!
//! **No openEHR spec governs eventing: our own design/extension.** A reader is
//! named by the `reader` element of a grant of
//! [`Operation::ReadChangeFeed`] in force, read per request from the policy
//! grants; the registry is reconciled with them at boot and before every
//! prune, and on a feed call whose granted readers differ from the set this
//! replica last reconciled it with, or that finds its reader inactive. While a reader is granted, every commit writes one
//! PHI-free row into its domain's `event_outbox` in the commit's own
//! transaction, and it goes on writing them after the last grant ended until
//! the prune has removed a row no reader granted before has read. The clinical and
//! the party domain each keep their own outbox, with their own `seq`, and a
//! reader keeps one cursor per domain in that domain's `event_outbox_reader`.
//! A reader reads the rows after its cursor ([`read`]) and moves the cursor by
//! acknowledging ([`acknowledge`]); delivery onward, to a broker or anywhere
//! else, is the reader's. A reader that restored its own state from a backup
//! reads again from a position below its cursor, as long as the prune has
//! removed no row after it ([`Horizon`]). Any read from below a pruned row,
//! the cursor included, answers with the horizon instead of events.
//!
//! A read leaves out the clinical rows of an EHR that carries a legal mark
//! when it is read: a restriction of processing (GDPR Art. 18(2) leaves only
//! storage) or an unoverridden research objection (GDPR Art. 21(6),
//! `docs/law/eu/gdpr/text.html`). The feed then serves only the events the
//! access evaluator lets the request's caller, the feed's reader, read of
//! each EHR, as it judges any read of that EHR's data
//! ([`FerroEhrService::outbox_events`]), so nothing a directive denies the
//! reader is published. An erasure tombstone is served to every reader,
//! since each recipient is told of an erasure (GDPR Art. 19). What a read left
//! out is recorded for the reader, and once the mark is lifted or the denial
//! ends the event is served, also when the cursor has passed it ([`withheld`]).
//!
//! Commits can end in another order than the one they drew their `seq` in. A
//! commit therefore holds a shared advisory lock on its domain's outbox from
//! its insert to its end, and a read or an acknowledgement takes it
//! exclusively first: once granted, every `seq` drawn so far belongs to a
//! finished transaction, so a cursor never passes a row that becomes visible
//! after it.
//!
//! The prune deletes a row once it is older than the retention window and at
//! or below every active reader's cursor, so a reader that is down loses
//! nothing inside the window. A reader no grant in force names any more is
//! inactive and holds nothing back.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the PHI-free event envelope is open \
              operational JSON stored as jsonb (family 6, event rows)"
)]

pub mod config;
mod judge;
pub(crate) mod registered;
mod withheld;

use std::time::Duration;

use serde_json::{Map, Value};
use sqlx::types::Json;
use sqlx::{Connection as _, PgConnection, PgPool};

use crate::db::acquire::{AcquireError, acquire};
use crate::error::refusal::Missing;
use crate::error::{ErrorChain, ServiceError};
use crate::ids::EhrId;
use crate::party_binding::grants::capabilities::Capabilities;
use crate::party_binding::grants::live::LiveGrants;
use crate::party_binding::grants::operation::{Operation, READER};
use crate::service::FerroEhrService;

/// The exclusive form of the lock every outbox insert holds shared, keyed on
/// the connection's domain schema.
const EXCLUSIVE_LOCK: &str =
    "SELECT pg_advisory_xact_lock(hashtext(current_schema() || '.event_outbox'), 0)";

/// A failure of an outbox registry, feed or prune statement.
#[derive(Debug, thiserror::Error)]
pub enum OutboxError {
    /// No connection could be obtained from the pool.
    #[error(transparent)]
    Acquire(#[from] AcquireError),
    /// The statement failed on the acquired connection.
    #[error("outbox statement failed")]
    Database(#[from] sqlx::Error),
}

impl From<OutboxError> for ServiceError {
    fn from(error: OutboxError) -> Self {
        match error {
            OutboxError::Acquire(error) => Self::Acquire(error),
            OutboxError::Database(error) => Self::Database(error),
        }
    }
}

/// The domain whose outbox a feed call reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutboxDomain {
    /// The clinical outbox: EHR, composition, folder and contribution commits,
    /// and the erasure of an EHR.
    #[default]
    Clinical,
    /// The party outbox: demographic commits and the erasure of a party.
    Party,
}

impl OutboxDomain {
    /// Both outboxes.
    pub const ALL: [Self; 2] = [Self::Clinical, Self::Party];

    /// The token the feed's `domain` parameter names.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clinical => "clinical",
            Self::Party => "party",
        }
    }

    /// The domain `token` names, `None` for any other token.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|domain| domain.as_str() == token)
    }
}

/// What one boot reconciliation changed in one domain's reader registry.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Reconciled {
    /// The readers registered for the first time or made active again.
    pub registered: Vec<String>,
    /// The readers no change-feed grant in force names any more, now inactive.
    pub deactivated: Vec<String>,
    /// Whether the registry holds a reader the prune has taken no row from:
    /// one that is active, or that would resume without a loss.
    pub kept: bool,
}

/// Register every reader in `readers` as active and mark every other active
/// reader inactive, in one transaction.
///
/// A new reader starts at the highest `seq` the prune removed, so it reads
/// every row the outbox holds; a reader made active again keeps its cursor.
///
/// # Errors
///
/// [`OutboxError::Acquire`] when no connection can be obtained, and
/// [`OutboxError::Database`] when the registry cannot be written.
pub async fn reconcile(pool: &PgPool, readers: &[String]) -> Result<Reconciled, OutboxError> {
    let mut conn = acquire(pool).await?;
    let mut tx = conn.begin().await?;
    let mut registered: Vec<String> = sqlx::query_scalar(
        "INSERT INTO event_outbox_reader (reader, last_seq, active) \
         SELECT name, h.pruned_through, true \
         FROM unnest($1::text[]) AS name CROSS JOIN event_outbox_horizon h \
         ON CONFLICT (reader) DO UPDATE SET active = true, updated_at = now() \
            WHERE NOT event_outbox_reader.active \
         RETURNING reader",
    )
    .bind(readers)
    .fetch_all(&mut *tx)
    .await?;
    let mut deactivated: Vec<String> = sqlx::query_scalar(
        "UPDATE event_outbox_reader SET active = false, updated_at = now() \
         WHERE active AND reader <> ALL($1::text[]) RETURNING reader",
    )
    .bind(readers)
    .fetch_all(&mut *tx)
    .await?;
    let kept: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM event_outbox_reader r, event_outbox_horizon h \
         WHERE r.active OR r.last_seq >= h.pruned_through)",
    )
    .fetch_one(&mut *tx)
    .await?;
    // NOTE: our own design (#5762), the outbox delivery, which runs outside any request.
    tx.commit().await?;
    registered.sort_unstable();
    deactivated.sort_unstable();
    Ok(Reconciled {
        registered,
        deactivated,
        kept,
    })
}

/// Logs what one reconciliation of `domain` changed, when it changed
/// anything.
fn log_reconciled(domain: OutboxDomain, reconciled: &Reconciled) {
    if !reconciled.registered.is_empty() || !reconciled.deactivated.is_empty() {
        tracing::info!(
            domain = domain.as_str(),
            registered = ?reconciled.registered,
            deactivated = ?reconciled.deactivated,
            "outbox readers reconciled with the change-feed grants"
        );
    }
}

/// One event of the feed: the stored envelope with its delivery `seq`.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct FeedEvent {
    /// The row's place in its domain's outbox.
    pub seq: i64,
    /// The stored PHI-free envelope, its members beside `seq`.
    #[serde(flatten)]
    pub envelope: Map<String, Value>,
    /// The EHR the event is about, which the access evaluator judges it by;
    /// `None` for a demographic commit.
    #[serde(skip)]
    ehr_id: Option<EhrId>,
    /// The contribution the event announces; `None` for an erasure.
    #[serde(skip)]
    contribution_id: Option<uuid::Uuid>,
    /// Whether the EHR carried a legal mark when the row was read, which
    /// withholds the event from every reader.
    #[serde(skip)]
    marked: bool,
}

/// The active reader's cursor, under a row lock when `lock` is set; `None`
/// for a reader that is unknown or inactive.
async fn active_cursor(
    conn: &mut PgConnection,
    reader: &str,
    lock: bool,
) -> Result<Option<i64>, sqlx::Error> {
    let sql = if lock {
        "SELECT last_seq FROM event_outbox_reader WHERE reader = $1 AND active FOR UPDATE"
    } else {
        "SELECT last_seq FROM event_outbox_reader WHERE reader = $1 AND active"
    };
    sqlx::query_scalar(sql)
        .bind(reader)
        .fetch_optional(&mut *conn)
        .await
}

/// The highest pruned `seq` beside the rows after a position, in one
/// snapshot, so no prune comes between the two; the row columns are `NULL`
/// when no row follows. A clinical row says whether its EHR carries a legal
/// mark, and one written again for a single reader (`$3`) is that reader's
/// alone; only the clinical schema has either.
const fn feed_sql(domain: OutboxDomain) -> &'static str {
    match domain {
        OutboxDomain::Clinical => {
            "SELECT h.pruned_through, f.seq, f.envelope, f.ehr_id, f.contribution_id, f.marked, \
                 EXISTS (SELECT 1 FROM event_outbox_withheld w WHERE w.reader = $3) AS withheld \
             FROM event_outbox_horizon h LEFT JOIN LATERAL ( \
                 SELECT o.seq, o.envelope, o.ehr_id, o.contribution_id, \
                     EXISTS (SELECT 1 FROM ehr e WHERE e.id = o.ehr_id \
                         AND (e.restricted_at IS NOT NULL \
                              OR (e.research_objected_at IS NOT NULL \
                                  AND e.research_objection_ground IS NULL))) AS marked \
                 FROM event_outbox o \
                 WHERE o.seq > $1 AND (o.reader IS NULL OR o.reader = $3) \
                 ORDER BY o.seq LIMIT $2) f ON true \
             ORDER BY f.seq"
        }
        OutboxDomain::Party => {
            "SELECT h.pruned_through, f.seq, f.envelope, f.ehr_id, f.contribution_id, \
                 false AS marked, false AS withheld \
             FROM event_outbox_horizon h LEFT JOIN LATERAL ( \
                 SELECT o.seq, o.envelope, o.ehr_id, o.contribution_id FROM event_outbox o \
                 WHERE o.seq > $1 ORDER BY o.seq LIMIT $2) f ON true \
             ORDER BY f.seq"
        }
    }
}

/// One row of [`feed_sql`]: the highest pruned `seq`, then the stored outbox
/// row and whether its EHR is marked, all `None` when no row follows the
/// position, and whether the reader has withheld events.
type FeedRow = (
    i64,
    Option<i64>,
    Option<Json<Map<String, Value>>>,
    Option<uuid::Uuid>,
    Option<uuid::Uuid>,
    Option<bool>,
    bool,
);

/// The rows one [`read`] found, not yet judged.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The rows in `seq` order.
    pub events: Vec<FeedEvent>,
    /// Whether the outbox holds events the reader was not served before
    /// ([`withheld`]).
    pub withheld: bool,
}

/// What a read of the feed answers: the events in `seq` order, or the horizon
/// when the prune removed a row after the position it reads from.
pub type Events = Result<Vec<FeedEvent>, Horizon>;

/// Where a read of the feed starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    /// After the reader's cursor.
    Cursor,
    /// After a `seq`, which may lie below the reader's cursor.
    Seq(i64),
}

/// What the prune has left of an outbox: the highest `seq` it removed and the
/// oldest row it kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Horizon {
    /// The highest `seq` the prune removed; a read from a position below it
    /// may miss rows.
    pub pruned_through: i64,
    /// The oldest `seq` the outbox holds, `None` when it holds none.
    pub oldest_seq: Option<i64>,
}

/// The horizon of the domain `pool`'s own outbox.
///
/// # Errors
///
/// [`OutboxError::Acquire`] when no connection can be obtained, and
/// [`OutboxError::Database`] when the outbox cannot be read.
pub async fn horizon(pool: &PgPool) -> Result<Horizon, OutboxError> {
    Ok(horizon_on(&mut *acquire(pool).await?).await?)
}

/// The horizon of the outbox `conn` reads.
async fn horizon_on(conn: &mut PgConnection) -> Result<Horizon, sqlx::Error> {
    let (pruned_through, oldest_seq) = sqlx::query_as(
        "SELECT h.pruned_through, (SELECT min(seq) FROM event_outbox) \
         FROM event_outbox_horizon h",
    )
    .fetch_one(conn)
    .await?;
    Ok(Horizon {
        pruned_through,
        oldest_seq,
    })
}

/// Up to `limit` rows of `domain`'s outbox after where `after` says, in
/// `seq` order; `None` when the reader is unknown or inactive, and the
/// horizon when the prune removed a row after that position.
///
/// The rows are not yet judged: the feed serves them through
/// [`FerroEhrService::outbox_events`], which leaves out what a legal mark or a
/// directive withholds.
///
/// # Errors
///
/// [`OutboxError::Acquire`] when no connection can be obtained, and
/// [`OutboxError::Database`] when the registry or the outbox cannot be read.
pub async fn read(
    pool: &PgPool,
    domain: OutboxDomain,
    reader: &str,
    after: After,
    limit: i64,
) -> Result<Option<Result<Page, Horizon>>, OutboxError> {
    let mut conn = acquire(pool).await?;
    let mut tx = conn.begin().await?;
    sqlx::query(EXCLUSIVE_LOCK).execute(&mut *tx).await?;
    let Some(cursor) = active_cursor(&mut tx, reader, false).await? else {
        tx.rollback().await?;
        return Ok(None);
    };
    let from = match after {
        After::Cursor => cursor,
        After::Seq(seq) => seq,
    };
    let statement = sqlx::query_as(feed_sql(domain)).bind(from).bind(limit);
    let rows: Vec<FeedRow> = match domain {
        OutboxDomain::Clinical => statement.bind(reader),
        OutboxDomain::Party => statement,
    }
    .fetch_all(&mut *tx)
    .await?;
    if rows.first().is_some_and(|(pruned, ..)| from < *pruned) {
        let horizon = horizon_on(&mut tx).await?;
        tx.rollback().await?;
        return Ok(Some(Err(horizon)));
    }
    // NOTE: our own design (#5762), the outbox delivery, which runs outside any request.
    tx.commit().await?;
    let withheld = rows.first().is_some_and(|(.., withheld)| *withheld);
    let events = rows
        .into_iter()
        .filter_map(|(_, seq, envelope, ehr_id, contribution_id, marked, _)| {
            let Json(envelope) = envelope?;
            Some(FeedEvent {
                seq: seq?,
                envelope,
                ehr_id: ehr_id.map(EhrId),
                contribution_id,
                marked: marked.unwrap_or_default(),
            })
        })
        .collect();
    Ok(Some(Ok(Page { events, withheld })))
}

/// The answer to an acknowledgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acknowledged {
    /// The cursor is at the acknowledged `seq`, moved or already there.
    Moved,
    /// The reader is unknown or inactive.
    Unknown,
    /// The acknowledged `seq` lies below the reader's cursor.
    Behind {
        /// The reader's cursor.
        cursor: i64,
    },
    /// The acknowledged `seq` lies above the highest row of the outbox.
    PastTail {
        /// The highest `seq` the reader may acknowledge.
        tail: i64,
    },
}

/// Move the active `reader`'s cursor to `last_seq`.
///
/// Acknowledging the current cursor again is [`Acknowledged::Moved`]; a
/// `last_seq` below the cursor or above the highest row, held or pruned,
/// moves nothing. Acknowledging the highest pruned `seq` is how a reader goes
/// on after it lost rows.
///
/// # Errors
///
/// [`OutboxError::Acquire`] when no connection can be obtained, and
/// [`OutboxError::Database`] when the registry cannot be read or written.
pub async fn acknowledge(
    pool: &PgPool,
    reader: &str,
    last_seq: i64,
) -> Result<Acknowledged, OutboxError> {
    let mut conn = acquire(pool).await?;
    let mut tx = conn.begin().await?;
    sqlx::query(EXCLUSIVE_LOCK).execute(&mut *tx).await?;
    let Some(cursor) = active_cursor(&mut tx, reader, true).await? else {
        tx.rollback().await?;
        return Ok(Acknowledged::Unknown);
    };
    if last_seq < cursor {
        tx.rollback().await?;
        return Ok(Acknowledged::Behind { cursor });
    }
    let tail: i64 = sqlx::query_scalar(
        "SELECT GREATEST($1, h.pruned_through, (SELECT max(seq) FROM event_outbox)) \
         FROM event_outbox_horizon h",
    )
    .bind(cursor)
    .fetch_one(&mut *tx)
    .await?;
    if last_seq > tail {
        tx.rollback().await?;
        return Ok(Acknowledged::PastTail { tail });
    }
    sqlx::query(
        "UPDATE event_outbox_reader SET last_seq = $2, updated_at = now() WHERE reader = $1",
    )
    .bind(reader)
    .bind(last_seq)
    .execute(&mut *tx)
    .await?;
    // NOTE: our own design (#5762), the outbox delivery, which runs outside any request.
    tx.commit().await?;
    Ok(Acknowledged::Moved)
}

/// Delete the rows older than the retention window that every active reader
/// has acknowledged, in the domain `pool`'s own outbox. Returns the number
/// pruned.
///
/// The outbox's `pruned_through` rises to the highest `seq` removed. The floor is the lowest cursor among the active readers, read in the same
/// statement; with none the window alone decides.
///
/// # Errors
///
/// [`OutboxError::Acquire`] when no connection can be obtained, and
/// [`OutboxError::Database`] when the delete fails.
pub async fn prune(pool: &PgPool, retention: Duration) -> Result<u64, OutboxError> {
    let cutoff = format!("{} milliseconds", retention.as_millis());
    let pruned: i64 = sqlx::query_scalar(
        "WITH pruned AS ( \
             DELETE FROM event_outbox \
             WHERE committed_at < now() - $1::interval \
               AND seq <= COALESCE( \
                     (SELECT min(last_seq) FROM event_outbox_reader WHERE active), seq) \
             RETURNING seq), \
         raised AS ( \
             UPDATE event_outbox_horizon h SET pruned_through = top.seq \
             FROM (SELECT max(seq) AS seq FROM pruned) top \
             WHERE top.seq > h.pruned_through \
             RETURNING 1) \
         SELECT count(*) FROM pruned",
    )
    .bind(cutoff)
    .fetch_one(&mut *acquire(pool).await?)
    .await?;
    let pruned = pruned.unsigned_abs();
    if pruned > 0 {
        tracing::debug!("pruned {pruned} outbox rows past retention");
    }
    Ok(pruned)
}

/// Reconcile the reader registry with the change-feed grants of `service`
/// and prune both outboxes every `interval`, for as long as the task runs.
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel: the binary aborts it \
              at exit, as it does the planner-statistics refresh"
)]
pub async fn scheduled_prune(
    service: std::sync::Arc<FerroEhrService>,
    retention: Duration,
    interval: Duration,
) {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        if let Err(error) = service.reconcile_change_feed().await {
            tracing::warn!(
                error = %ErrorChain::new(&error),
                "reconciling the outbox readers failed; no outbox is pruned before the next pass"
            );
            continue;
        }
        for domain in OutboxDomain::ALL {
            if let Err(error) = prune(service.outbox_pool(domain), retention).await {
                tracing::warn!(
                    domain = domain.as_str(),
                    error = %ErrorChain::new(&error),
                    "pruning the outbox failed; the next pass runs on schedule"
                );
            }
        }
    }
}

/// When a commit writes its outbox row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutboxGate {
    /// On every commit: a bare service (tests, embeddings) never silently
    /// drops an event.
    #[default]
    Always,
    /// While a change-feed grant in force names a reader, or a reader granted
    /// before would resume without a loss: the binary's gate, so the
    /// `event_outbox` insert is skipped while no reader will read it.
    WhileGranted,
}

/// The readers the grants of [`Operation::ReadChangeFeed`] in force at `now`
/// name, from `grants`' copy, sorted; a name outside the registry's grammar,
/// which the `ROLE` commit refuses, names none.
#[must_use]
pub fn granted_readers(grants: &LiveGrants, now: jiff::Timestamp) -> Vec<String> {
    let mut readers: Vec<String> = grants
        .all_in_force(Operation::ReadChangeFeed, now)
        .iter()
        .flat_map(|(_, grant)| grant.credentials().identified(READER))
        .filter(|reader| config::is_reader_name(reader))
        .map(str::to_owned)
        .collect();
    readers.sort_unstable();
    readers.dedup();
    readers
}

impl FerroEhrService {
    /// The pool serving `domain`'s outbox.
    const fn outbox_pool(&self, domain: OutboxDomain) -> &PgPool {
        match domain {
            OutboxDomain::Clinical => &self.pool,
            OutboxDomain::Party => &self.demographic_pool,
        }
    }

    /// Whether a commit now writes its outbox row, under the gate the
    /// service holds. A reader whose grant ended resumes at its cursor when it
    /// is granted again, so commits go on writing rows until the prune has
    /// taken one from every such reader, which its next read then answers.
    pub(crate) fn outbox_written(&self) -> bool {
        match self.outbox_gate {
            OutboxGate::Always => true,
            OutboxGate::WhileGranted => {
                let granted = !granted_readers(self.grants(), jiff::Timestamp::now()).is_empty();
                if granted {
                    self.outbox_registered.keep();
                }
                granted || self.outbox_registered.keeps()
            }
        }
    }

    /// The readers the change-feed grants in force name, after reading the
    /// grants when this replica's copy is stale.
    ///
    /// # Errors
    /// [`ServiceError::Storage`] when the grants must be read and the party
    /// store cannot answer.
    pub async fn change_feed_readers(&self) -> Result<Vec<String>, ServiceError> {
        Ok(granted_readers(
            self.fresh_grants().await?,
            jiff::Timestamp::now(),
        ))
    }

    /// Reconcile both outboxes' reader registries with the change-feed grants
    /// in force: a newly granted reader is registered, and one no grant names
    /// any more is inactive.
    ///
    /// # Errors
    /// As [`Self::change_feed_readers`], and the [`reconcile`] failures.
    pub async fn reconcile_change_feed(&self) -> Result<(), ServiceError> {
        let readers = self.change_feed_readers().await?;
        for domain in OutboxDomain::ALL {
            self.reconcile_registry(domain, &readers).await?;
        }
        Ok(())
    }

    /// Reconcile `domain`'s registry with `readers` and remember the set it
    /// now holds; a failure forgets it, so the next feed call reconciles.
    async fn reconcile_registry(
        &self,
        domain: OutboxDomain,
        readers: &[String],
    ) -> Result<(), ServiceError> {
        self.outbox_registered.set(domain, None);
        let reconciled = reconcile(self.outbox_pool(domain), readers).await?;
        log_reconciled(domain, &reconciled);
        self.outbox_registered.set(domain, Some(readers));
        self.outbox_registered.set_kept(domain, reconciled.kept);
        Ok(())
    }

    /// The registry of `domain` reconciled with the change-feed grants, once
    /// `reader` is one they name and, when the request has a caller, one the
    /// caller's own grant names; with `again` unset, a registry this replica
    /// last reconciled with the same readers is not written.
    async fn granted_reader(
        &self,
        domain: OutboxDomain,
        reader: &str,
        again: bool,
    ) -> Result<(), ServiceError> {
        let readers = self.change_feed_readers().await?;
        if !readers.iter().any(|granted| granted == reader) {
            return Err(unknown_reader(reader));
        }
        if crate::versioning::committer::current_committer().is_some() {
            let capabilities = Capabilities::current();
            let own = capabilities
                .of(Operation::ReadChangeFeed)
                .any(|grant| grant.credentials().identified(READER).contains(&reader));
            if !own {
                return Err(ServiceError::not_permitted(format!(
                    "the outbox reader {reader:?} is read only by a caller whose own \
                     read_change_feed grant names it"
                )));
            }
        }
        if again || !self.outbox_registered.holds(domain, &readers) {
            self.reconcile_registry(domain, &readers).await?;
        }
        Ok(())
    }

    /// Up to `limit` events of `domain`'s outbox from where `after` says, in
    /// `seq` order, leaving out every clinical event of an EHR that carries a
    /// legal mark, and every one the access evaluator
    /// would not let the running request's caller read: a directive that
    /// binds it and denies the data, the access policy it does not meet, or
    /// the default of an EHR with no settings. Each event is judged on the
    /// objects its contribution wrote; an erasure is served to every reader.
    /// Outside a request the marks alone withhold. A read moves no cursor.
    ///
    /// What is left out is recorded for the reader. A read from the cursor
    /// that reaches the tail writes again, for this reader, what it was not
    /// served before and may read now, and goes on to serve it.
    ///
    /// The rows left out do not shorten the page: the read goes on past them
    /// until it holds `limit` events or reaches the tail. It answers the
    /// [`Horizon`] when the prune removed a row after the position, before or
    /// during the read: `reader` lost events.
    ///
    /// # Errors
    ///
    /// [`ServiceError::NotFound`] when no change-feed grant in force names the
    /// reader, [`ServiceError::Forbidden`] when the request's caller holds no
    /// grant naming it, `service_overloaded` (`503`) when the access settings
    /// cannot be read, and a database failure otherwise.
    pub async fn outbox_events(
        &self,
        domain: OutboxDomain,
        reader: &str,
        after: After,
        limit: i64,
    ) -> Result<Events, ServiceError> {
        self.granted_reader(domain, reader, false).await?;
        let pool = self.outbox_pool(domain);
        let wanted = usize::try_from(limit).unwrap_or(0);
        let mut judge_again = after == After::Cursor;
        let mut served = Vec::new();
        let mut after = after;
        let mut again = true;
        loop {
            let Some(page) = read(pool, domain, reader, after, limit).await? else {
                if !std::mem::take(&mut again) {
                    return Err(unknown_reader(reader));
                }
                // NOTE: our own design (#7478), another replica's grants copy deactivated the reader.
                self.granted_reader(domain, reader, true).await?;
                continue;
            };
            let Page {
                events: page,
                withheld,
            } = match page {
                Ok(page) => page,
                Err(horizon) => return Ok(Err(horizon)),
            };
            let full = page.len() >= wanted && wanted > 0;
            if let Some(last) = page.last() {
                after = After::Seq(last.seq);
            }
            served.extend(match domain {
                OutboxDomain::Clinical => self.served_of(reader, page).await?,
                OutboxDomain::Party => page,
            });
            if served.len() >= wanted {
                break;
            }
            if !full {
                let more = withheld
                    && std::mem::take(&mut judge_again)
                    && self.write_withheld_again(reader).await?;
                if !more {
                    break;
                }
            }
        }
        served.truncate(wanted);
        Ok(Ok(served))
    }

    /// Move `reader`'s cursor over `domain`'s outbox to `last_seq`.
    ///
    /// # Errors
    ///
    /// [`ServiceError::NotFound`] when no change-feed grant in force names the
    /// reader, [`ServiceError::Forbidden`] when the request's caller holds no
    /// grant naming it, [`ServiceError::Conflict`] when `last_seq` lies below
    /// the cursor or above the highest row, and a database failure otherwise.
    pub async fn outbox_acknowledge(
        &self,
        domain: OutboxDomain,
        reader: &str,
        last_seq: i64,
    ) -> Result<(), ServiceError> {
        self.granted_reader(domain, reader, false).await?;
        let mut acknowledged = acknowledge(self.outbox_pool(domain), reader, last_seq).await?;
        if acknowledged == Acknowledged::Unknown {
            self.granted_reader(domain, reader, true).await?;
            acknowledged = acknowledge(self.outbox_pool(domain), reader, last_seq).await?;
        }
        match acknowledged {
            Acknowledged::Moved => Ok(()),
            Acknowledged::Unknown => Err(unknown_reader(reader)),
            Acknowledged::Behind { cursor } => Err(ServiceError::conflict(format!(
                "last_seq {last_seq} lies below the cursor of reader {reader:?}, which is at \
                 {cursor}; a cursor never moves back"
            ))),
            Acknowledged::PastTail { tail } => Err(ServiceError::conflict(format!(
                "last_seq {last_seq} lies past the highest outbox row the reader \
                 {reader:?} can acknowledge, {tail}"
            ))),
        }
    }
}

/// The `404` of a reader that is unknown or inactive.
fn unknown_reader(reader: &str) -> ServiceError {
    ServiceError::not_found(
        Missing::VersionedObject,
        format!(
            "no active outbox reader {reader:?}; a reader is named by a read_change_feed grant \
             in force"
        ),
    )
}
