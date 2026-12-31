// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Concrete health indicators: the dependency-touching checks (DB pool,
//! migrations, audit sender, event publisher) implementing the family's
//! [`HealthIndicator`] trait.
//!
//! The binary constructs them over the live handles and registers them into
//! a [`ferrohealth_health::registry::Registry`] at boot; the HTTP probes live
//! in the protocol adapter (`ferroehr-rest`). `db` and `migrations` read
//! `down` when they fail, which withdraws readiness, and so does
//! `log_retention` while the access policy's retention does not read; every
//! other indicator reads at worst `degraded`, so it reports without taking the
//! instance out of rotation.
//!
//! No openEHR spec governs health probes — our own operational design.

use std::sync::Arc;

use crate::access_log::publish::{Publication, PublicationState};
use crate::db::acquire::acquire;
use crate::instance::{Agreement, Instances};
use crate::policy_register::listen::Listened;
use crate::system_log::chain_check::{ChainCheck, ChainCheckState};
use crate::system_log::config::AuditPosture;
use crate::system_log::sender::{AuditSender, DeliveryStatus};
use crate::withdrawals::store::Waits;
use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};
use sqlx::PgPool;
use tokio::sync::watch;

/// `db` — a bounded `SELECT 1` liveness ping. Required for readiness.
#[derive(Debug)]
pub struct DbHealth {
    pool: PgPool,
}

impl DbHealth {
    /// Construct over the application pool.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl HealthIndicator for DbHealth {
    fn name(&self) -> &'static str {
        "db"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let mut conn = match acquire(&self.pool).await {
                Ok(conn) => conn,
                Err(e) => {
                    tracing::error!(error = %e.driver(), "health: no database connection");
                    return Outcome::down("database ping failed");
                }
            };
            match sqlx::query("SELECT 1").execute(&mut *conn).await {
                Ok(_) => Outcome::up(),
                Err(e) => {
                    // The health family is UNAUTHENTICATED by design (orchestrator
                    // probes), and an `sqlx::Error` Display can name the DSN host,
                    // the database, the role, or SQL text. The operator reads the
                    // cause here; the wire gets the fact alone.
                    tracing::error!(error = %e, "health: database ping failed");
                    Outcome::down("database ping failed")
                }
            }
        })
    }
}

/// `migrations` — verifies the greenfield schema is present (the
/// `clinical.node`, `clinical.version` and `clinical.vo_head` core relations
/// exist). Required for readiness.
#[derive(Debug)]
pub struct MigrationsHealth {
    pool: PgPool,
}

impl MigrationsHealth {
    /// Construct over the application pool.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl HealthIndicator for MigrationsHealth {
    fn name(&self) -> &'static str {
        "migrations"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let query = "SELECT (to_regclass('clinical.node') IS NOT NULL \
                 AND to_regclass('clinical.version') IS NOT NULL \
                 AND to_regclass('clinical.vo_head') IS NOT NULL) AS applied";
            let mut conn = match acquire(&self.pool).await {
                Ok(conn) => conn,
                Err(e) => {
                    tracing::error!(error = %e.driver(), "health: no database connection");
                    return Outcome::down("migration check failed");
                }
            };
            match sqlx::query_scalar::<_, bool>(query)
                .fetch_one(&mut *conn)
                .await
            {
                Ok(true) => Outcome::up(),
                Ok(false) => Outcome::down("core schema tables missing (migrations not applied)"),
                Err(e) => {
                    tracing::error!(error = %e, "health: migration check failed");
                    Outcome::down("migration check failed")
                }
            }
        })
    }
}

/// `audit_sender`: reports the audit posture and how far the sealer is
/// behind the records.
///
/// Registered whether or not auditing is on (#3238): a deployment that writes
/// no access log reads `DEGRADED` with the consequence spelled out, so
/// monitoring can see the silence instead of a missing row. With auditing on,
/// a log whose oldest unsealed record waits longer than [`SEAL_LAG`] for its
/// seal reads `DEGRADED` with its age: the records are durable and readable,
/// and the seals are behind. Records held
/// longer than the reconciler's grace belong to a write whose process stopped
/// before releasing them (#5762) and read `DEGRADED` with their count and
/// age until a reconciler resolves them. None of these flips readiness, only
/// the aggregate to `DEGRADED`.
#[derive(Debug)]
pub struct AuditHealth {
    sender: Option<AuditSender>,
    posture: AuditPosture,
}

/// How long the oldest record may wait past the last sealed window before
/// the indicator reads `DEGRADED`; our own design, three seal intervals.
pub const SEAL_LAG: std::time::Duration = std::time::Duration::from_secs(180);

impl AuditHealth {
    /// Construct over the live audit sender and the configured posture.
    #[must_use]
    pub fn new(sender: AuditSender, posture: AuditPosture) -> Self {
        Self {
            sender: Some(sender),
            posture,
        }
    }

    /// The indicator for a deployment that wired no sender: auditing is off.
    #[must_use]
    pub fn disabled(posture: AuditPosture) -> Self {
        Self {
            sender: None,
            posture,
        }
    }
}

impl HealthIndicator for AuditHealth {
    fn name(&self) -> &'static str {
        "audit_sender"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let sender = self.sender.as_ref().filter(|sender| sender.enabled());
            let Some(sender) = sender.filter(|_| self.posture.enabled) else {
                return Outcome::degraded(self.posture.cautions().first().copied().unwrap_or(
                    "auditing is disabled: no access log is written and the EHDS logging \
                     component is off (set [audit] enabled = true)",
                ));
            };
            let store = sender.store();
            let read = async {
                let mut conn = acquire(&store.pool).await?;
                crate::system_log::store::AuditStore::held_longer_than(
                    &mut conn,
                    crate::system_log::sender::reconciler::GRACE,
                )
                .await
            };
            let orphaned = match read.await {
                Ok(orphaned) => orphaned,
                Err(e) => {
                    tracing::error!(error = %e, "health: the audit reservations could not be read");
                    return Outcome::degraded("the audit reservations could not be read");
                }
            };
            if let Some((_, oldest)) = orphaned.first() {
                return Outcome::degraded(format!(
                    "{} audit reservations of stopped writes wait for the reconciler, the \
                     oldest {}s; their records are stored and held",
                    orphaned.len(),
                    oldest.as_secs()
                ));
            }
            match store.unsealed_age().await {
                Ok(Some(age)) if age > SEAL_LAG => Outcome::degraded(format!(
                    "the oldest audit record has waited {}s for its seal; the records are \
                     stored and readable and the sealer is behind",
                    age.as_secs()
                )),
                Ok(_) => Outcome::up(),
                Err(e) => {
                    tracing::error!(error = %e, "health: the audit seal state could not be read");
                    Outcome::degraded("the audit seal state could not be read")
                }
            }
        })
    }
}

/// `audit_delivery` — reports each forwarder delivering to an external ARR.
///
/// Each `ihe-atna` forwarder names the records waiting, those parked
/// because the repository refused them or they could not be rendered or
/// retention removed them first (#6242), and whether the last attempt reached
/// it.
///
/// A repository that cannot be reached, or a parked record, reads
/// `DEGRADED`: the records wait in their store and nothing is lost yet, so
/// readiness never flips; a parked record keeps it degraded until an
/// operator retries or dismisses it. Registered only when a repository is configured.
#[derive(Debug)]
pub struct AuditDeliveryHealth {
    delivery: DeliveryStatus,
}

impl AuditDeliveryHealth {
    /// Constructs over the forwarders' shared status.
    #[must_use]
    pub fn new(delivery: DeliveryStatus) -> Self {
        Self { delivery }
    }
}

impl HealthIndicator for AuditDeliveryHealth {
    fn name(&self) -> &'static str {
        "audit_delivery"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let mut degraded = false;
            let parts: Vec<String> = self
                .delivery
                .statuses()
                .into_iter()
                .map(|(sink, status)| {
                    if !status.reachable || status.depth.quarantined > 0 {
                        degraded = true;
                    }
                    format!(
                        "{sink}: {} waiting, {} parked, {} delivered, {}{}",
                        status.depth.waiting(),
                        status.depth.quarantined,
                        status.delivered,
                        if status.reachable {
                            "reachable"
                        } else {
                            "unreachable"
                        },
                        if status.durable {
                            ""
                        } else {
                            ", held in memory"
                        },
                    )
                })
                .collect();
            let detail = parts.join("; ");
            if degraded {
                Outcome::degraded(detail)
            } else {
                Outcome::up()
            }
        })
    }
}

/// `audit_chain` — reports the latest scheduled verification of the local
/// audit store's hash chain.
///
/// Damage and an unverifiable trail both read `DEGRADED`, each naming the
/// finding, and so does an intact trail whose oldest unverified record is
/// older than `[audit.store] max_verify_lag` (#5779). None flips
/// readiness, because the trail still records while the damage or the
/// backlog is dealt with. Registered only when the scheduled verification
/// runs.
#[derive(Debug)]
pub struct AuditChainHealth {
    check: ChainCheck,
}

impl AuditChainHealth {
    /// Constructs over the scheduled verification's shared result.
    #[must_use]
    pub fn new(check: ChainCheck) -> Self {
        Self { check }
    }
}

impl HealthIndicator for AuditChainHealth {
    fn name(&self) -> &'static str {
        "audit_chain"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            match self.check.state() {
                ChainCheckState::Pending | ChainCheckState::Intact { .. } => {
                    match self.check.lag_beyond_bound(jiff::Timestamp::now()) {
                        None => Outcome::up(),
                        Some((chain, lag, age)) => Outcome::degraded(format!(
                            "the {} chain's verification is {} records behind its head; \
                             the oldest unverified record waited {}s, beyond max_verify_lag",
                            chain.as_str(),
                            lag.entries,
                            age.as_secs()
                        )),
                    }
                }
                ChainCheckState::Damaged {
                    at,
                    total,
                    findings,
                } => {
                    let first = findings.first().map_or_else(String::new, |finding| {
                        let position = finding.chain_seq.map_or_else(
                            || "chain state".to_owned(),
                            |seq| format!("position {seq}"),
                        );
                        format!(
                            "; first in the {} chain at {position}: {}",
                            finding.chain.as_str(),
                            finding.finding
                        )
                    });
                    Outcome::degraded(format!(
                        "audit trail DAMAGED at {at}: {total} finding(s){first}; see \
                         ferroehr audit-chain verify and ferroehr access-log verify"
                    ))
                }
                ChainCheckState::Unverifiable { at, reason } => Outcome::degraded(format!(
                    "the hash chain could not be verified at {at}: {reason}"
                )),
            }
        })
    }
}

/// `policy_listeners` — reports whether each policy copy's LISTEN connection
/// is up.
///
/// A replica holds the `EHR_ACCESS` settings, the policy grants, the
/// operational-policy registers and the access policy in memory, each kept
/// fresh by a notification channel. While a listener is down, every request
/// reads that policy from the store, so every decision stays correct and only
/// latency changes. The indicator therefore reads `DEGRADED`, naming each lost
/// listener, and never takes the instance out of rotation. No openEHR spec
/// governs this: our own design (#5594).
#[derive(Debug)]
pub struct PolicyListenersHealth {
    listeners: Vec<(&'static str, Arc<Listened>)>,
}

impl PolicyListenersHealth {
    /// Constructs over each policy copy's listener, by the name the
    /// indicator reports it under.
    #[must_use]
    pub fn new(listeners: Vec<(&'static str, Arc<Listened>)>) -> Self {
        Self { listeners }
    }
}

impl HealthIndicator for PolicyListenersHealth {
    fn name(&self) -> &'static str {
        "policy_listeners"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let lost: Vec<&str> = self
                .listeners
                .iter()
                .filter(|(_, listened)| !listened.is_listening())
                .map(|(name, _)| *name)
                .collect();
            if lost.is_empty() {
                Outcome::up()
            } else {
                Outcome::degraded(format!(
                    "listener lost: {}; every request reads that policy from the database \
                     until the listener connects again",
                    lost.join(", ")
                ))
            }
        })
    }
}

/// `withdrawal_journal`: whether every withdrawal is in the journal outside the
/// database (`[recovery]`).
///
/// An act that waits is in force and would be lost with the database, so the
/// indicator reads `DEGRADED` and takes the instance out of no rotation. No
/// openEHR spec governs this: our own design (#8361).
#[derive(Debug)]
pub struct WithdrawalJournalHealth {
    behind: watch::Receiver<Option<Waits>>,
    damaged: Arc<std::sync::atomic::AtomicBool>,
    held: Arc<std::sync::atomic::AtomicU64>,
}

impl WithdrawalJournalHealth {
    /// Constructs over what the copier of the journal last found: what waits while the
    /// journal takes no act, whether one of its lines is `damaged`, and how many erased EHRs
    /// a replay after a restore has `held` for a person.
    #[must_use]
    pub const fn new(
        behind: watch::Receiver<Option<Waits>>,
        damaged: Arc<std::sync::atomic::AtomicBool>,
        held: Arc<std::sync::atomic::AtomicU64>,
    ) -> Self {
        Self {
            behind,
            damaged,
            held,
        }
    }
}

impl HealthIndicator for WithdrawalJournalHealth {
    fn name(&self) -> &'static str {
        "withdrawal_journal"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let behind = *self.behind.borrow();
            if let Some(waits) = behind {
                Outcome::degraded(format!(
                    "the journal of withdrawals cannot be written or does not answer: the erasure \
                     of an EHR, a new restriction, hold or objection, and a change of access \
                     settings, of the access policy or of an EHR's status are refused until \
                     [recovery] journal_dir can be written. {waits}"
                ))
            } else if self.damaged.load(std::sync::atomic::Ordering::Acquire) {
                Outcome::degraded(
                    "a line of the journal of withdrawals does not read: every act is copied and \
                     none is refused, and a replay after a restore would stop at that line. The \
                     log names it and what to do",
                )
            } else {
                match self.held.load(std::sync::atomic::Ordering::Acquire) {
                    0 => Outcome::up(),
                    held => Outcome::degraded(format!(
                        "{held} erased records are held after a restore, because a document in \
                         each is another person's or may be. A person has to decide on each \
                         and erase it again: `ferroehr recovery owed` names those whose act is \
                         not closed"
                    )),
                }
            }
        })
    }
}

/// `log_retention`: whether the controller's access policy states how long
/// the access log keeps an entry (`ACCESS_POLICY.log_retention`).
///
/// With none stated every entry is kept without end, which meets every floor
/// a law sets but leaves the period undecided, and GDPR Art. 5(1)(e) makes
/// that period the controller's to set. So the indicator reads `DEGRADED`,
/// a warning that never takes the instance out of rotation. When the newest
/// version's retention does not read it reads `DOWN`, naming the version.
/// No openEHR spec governs this: our own design (#5660).
#[derive(Debug)]
pub struct LogRetentionHealth {
    policy: Arc<crate::access_policy::LivePolicy>,
}

impl LogRetentionHealth {
    /// Constructs over the access policy in force.
    #[must_use]
    pub fn new(policy: Arc<crate::access_policy::LivePolicy>) -> Self {
        Self { policy }
    }
}

impl HealthIndicator for LogRetentionHealth {
    fn name(&self) -> &'static str {
        "log_retention"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let retention = self.policy.retention_in_force();
            if let Some(version) = retention.unreadable {
                Outcome::down(format!(
                    "the access log retention of access policy version {version} does not read; \
                     records keep the last retention that read and nothing is purged until a \
                     version that reads is committed"
                ))
            } else if retention.last_good.is_declared() {
                Outcome::up()
            } else {
                Outcome::degraded(
                    "the access policy states no log_retention, so every access-log entry is \
                     kept without end; GDPR Art. 5(1)(e) makes the period the controller's to \
                     set in ACCESS_POLICY.log_retention",
                )
            }
        })
    }
}

/// `instances` — whether every live instance of the deployment signs with
/// this instance's key and runs its configuration ([`Instances`]).
///
/// An instance with another key writes access-log links the others cannot
/// vouch for, so a difference is shown from the start rather than found when
/// a chain fails to verify. Each instance keeps serving, so the indicator
/// reads `DEGRADED` and never takes the instance out of rotation. No openEHR
/// spec governs the process model: our own design (#5589).
#[derive(Debug)]
pub struct InstancesHealth {
    instances: Arc<Instances>,
}

impl InstancesHealth {
    /// Constructs over this instance among the deployment's instances.
    #[must_use]
    pub fn new(instances: Arc<Instances>) -> Self {
        Self { instances }
    }
}

impl HealthIndicator for InstancesHealth {
    fn name(&self) -> &'static str {
        "instances"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            match self.instances.agreement() {
                Agreement::Agrees { .. } => Outcome::up(),
                Agreement::Unread => {
                    Outcome::degraded("this instance has not compared itself with the others")
                }
                Agreement::Unknown => Outcome::degraded(
                    "the instances could not be compared: the instance table did not answer",
                ),
                Agreement::Differs(differences) => {
                    let named: Vec<String> = differences
                        .iter()
                        .map(|difference| {
                            let what = match (difference.signing_key, difference.configuration) {
                                (true, true) => "another signing key and configuration",
                                (true, false) => "another signing key",
                                _ => "another configuration",
                            };
                            format!(
                                "instance {} (FerroEHR {}) runs {what}",
                                difference.instance, difference.version
                            )
                        })
                        .collect();
                    Outcome::degraded(format!(
                        "{}; every instance must share the signing key and the configuration",
                        named.join("; ")
                    ))
                }
            }
        })
    }
}

/// `access_log_checkpoints` — reports whether the access log is sealed and
/// its checkpoints published outside the database.
///
/// The chainer seals what it appends in checkpoints stored beside the log, so a
/// change to a sealed entry is detected. Removing the newest entries together
/// with the checkpoints that seal them is detected only against a checkpoint
/// published outside the database, which is the recommended setup: a
/// write-once directory, an external witness (#7059), or both. The indicator
/// reads `DEGRADED` without a signing key, with neither target, while
/// publication fails, and while the witness holds the next deposit back with
/// `Retry-After`; the log still records, so it never takes the instance out of
/// rotation. No openEHR spec governs log publication: our own design (#5704).
#[derive(Debug)]
pub struct AccessLogCheckpointsHealth {
    seals: bool,
    publication: Publication,
}

impl AccessLogCheckpointsHealth {
    /// Constructs over whether the keyring holds a key that seals the log
    /// and the publication of its checkpoints.
    #[must_use]
    pub fn new(seals: bool, publication: Publication) -> Self {
        Self { seals, publication }
    }
}

impl HealthIndicator for AccessLogCheckpointsHealth {
    fn name(&self) -> &'static str {
        "access_log_checkpoints"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            if !self.seals {
                return Outcome::degraded(
                    "no OpenPGP key in the keyring: the access log is not sealed in signed \
                     checkpoints; configure [record.signing] in pgp mode",
                );
            }
            if !self.publication.publishes() {
                return Outcome::degraded(
                    "access-log checkpoints are not published outside the database, so removing \
                     the newest entries goes undetected; set [audit.access_log] \
                     publish_directory or [audit.access_log.witness]",
                );
            }
            let waiting = self
                .publication
                .witness()
                .and_then(crate::access_log::witness::Witness::not_before)
                .map_or_default(|until| {
                    format!("; the witness asked for no deposit before {until}")
                });
            match self.publication.state() {
                PublicationState::Pending | PublicationState::Published { .. } => Outcome::up(),
                PublicationState::Failed { at, reason } => Outcome::degraded(format!(
                    "the access-log checkpoint could not be published at {at}: {reason}{waiting}"
                )),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{AccessLogCheckpointsHealth, AuditHealth, DbHealth, MigrationsHealth};
    use crate::access_log::publish::Publication;
    use crate::system_log::config::{AuditConfig, AuditPosture};
    use ferrohealth_health::document::State;
    use ferrohealth_health::registry::HealthIndicator;

    /// A deployment with auditing off still carries the indicator, and it
    /// reads DEGRADED with the consequence stated, never a missing row (#3238).
    #[tokio::test]
    async fn a_disabled_audit_trail_reads_degraded_with_its_consequence() {
        let posture = AuditPosture::of(&AuditConfig {
            enabled: false,
            ..AuditConfig::default()
        });
        let indicator = AuditHealth::disabled(posture);
        assert_eq!(indicator.name(), "audit_sender");
        let health = indicator.check().await;
        assert_eq!(
            health.state(),
            State::Degraded,
            "a silent trail must not take the instance out of rotation"
        );
        let detail = health.detail().unwrap_or_default();
        assert!(
            detail.contains("disabled") && detail.contains("EHDS"),
            "{detail}"
        );
    }

    /// Auditing on states no caution, since every access it cannot record is
    /// refused; auditing off states the one caution.
    #[test]
    fn only_a_disabled_trail_is_a_stated_caution() {
        let on = AuditPosture::of(&AuditConfig::default());
        assert_eq!(on.cautions(), Vec::<&str>::new());
        let off = AuditPosture::of(&AuditConfig {
            enabled: false,
            ..AuditConfig::default()
        });
        assert_eq!(off.cautions().len(), 1);
        assert!(
            off.cautions()[0].contains("disabled"),
            "{:?}",
            off.cautions()
        );
    }

    /// A failing database probe must report the FACT and nothing else.
    ///
    /// The health family is always-on and unauthenticated (orchestrator probes),
    /// and an `sqlx::Error` Display can carry the DSN host, the database name and
    /// the connecting role. This forces a real connection failure — a pool
    /// pointed at a port nothing listens on — and asserts the served detail
    /// carries none of it.
    #[tokio::test]
    async fn a_failing_db_probe_discloses_no_connection_detail() {
        // Deliberately unreachable, and deliberately full of things that must not
        // appear on the wire: a role, a password, a host and a database name.
        let dsn = "postgres://secret_role:secret_password@127.0.0.1:1/secret_database";
        let pool = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(500))
            .connect_lazy(dsn)
            .expect("a lazy pool over a syntactically valid DSN should build");

        for health in [
            DbHealth::new(pool.clone()).check().await,
            MigrationsHealth::new(pool).check().await,
        ] {
            assert_eq!(health.state(), State::Down);
            let detail = health.detail().unwrap_or_default();
            for leaked in [
                "secret_role",
                "secret_password",
                "secret_database",
                "127.0.0.1",
                "postgres://",
                "SELECT",
                "to_regclass",
            ] {
                assert!(
                    !detail.contains(leaked),
                    "the unauthenticated health detail must not contain {leaked:?}: {detail:?}"
                );
            }
        }
    }

    /// The checkpoints indicator reads DEGRADED without a key and without a
    /// publication directory, each naming its consequence, and UP with both
    /// (#5704).
    #[tokio::test]
    async fn the_checkpoints_indicator_reads_degraded_until_they_are_published() {
        let unsealed = AccessLogCheckpointsHealth::new(false, Publication::new(None, None));
        let outcome = unsealed.check().await;
        assert_eq!(outcome.state(), State::Degraded);
        let detail = outcome.detail().unwrap_or_default();
        assert!(detail.contains("not sealed"), "{detail}");

        let unpublished = AccessLogCheckpointsHealth::new(true, Publication::new(None, None));
        let outcome = unpublished.check().await;
        assert_eq!(outcome.state(), State::Degraded);
        let detail = outcome.detail().unwrap_or_default();
        assert!(detail.contains("publish_directory"), "{detail}");

        let published = AccessLogCheckpointsHealth::new(
            true,
            Publication::new(Some(std::env::temp_dir()), None),
        );
        assert_eq!(published.check().await.state(), State::Up);
    }
}
