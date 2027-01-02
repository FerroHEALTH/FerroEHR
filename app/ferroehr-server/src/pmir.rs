// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The PMIR Patient Identity Consumer on the server, and `ferroehr pmir …`.
//!
//! The background tasks are the ITI-94 subscription kept at the Registry, the
//! reading back of the tied patients after it stood still (ITI-78, #8342) and
//! this replica's applier of the stored ITI-93 messages (PMIR 1.6.0 §2:3.93,
//! §2:3.94), with the `pmir_refused_messages` indicator. `ferroehr pmir …`
//! is the operator's list, retry and settlement of the refused messages
//! (#5725), has the tied patients read back, and holds the review of the merges
//! that were undone (#8332).
//!
//! An advisory lock keeps the subscription check, and a lease each message, to
//! one replica at a time. No specification governs the schedule: our own
//! design.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use clap::Subcommand;
use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::identity_feed::approval::Decided;
use ferroehr::service::demographic::identity_feed::config::FEED_PATH;
use ferroehr::service::demographic::identity_feed::confirmed::{Outcome, Which};
use ferroehr::service::demographic::identity_feed::end_claims::Ended;
use ferroehr::service::demographic::identity_feed::health::{FeedHealth, RefusedMessagesHealth};
use ferroehr::service::demographic::identity_feed::operator::Decision;
use ferroehr::service::demographic::identity_feed::read_back::ReadBack;
use ferroehr::service::demographic::identity_feed::subscribe::Subscription;
use ferroehr::versioning::committer::with_committer;
use ferrohealth_health::registry::HealthIndicator;

use crate::operator::{committer, os_account};

mod doubt;
mod undone;

/// `ferroehr pmir …` subcommands.
#[derive(Debug, Subcommand)]
pub enum PmirCmd {
    /// The messages of the feed.
    #[command(flatten)]
    Feed(FeedCmd),
    /// The merges that were undone.
    #[command(flatten)]
    Undone(undone::UndoneCmd),
    /// The records in doubt.
    #[command(flatten)]
    Doubt(doubt::DoubtCmd),
}

/// The subcommands on the messages of the feed.
///
/// Each names its operator, whom the access record of every message it
/// lists, retries or settles names, beside the operating-system account that
/// ran the command.
#[derive(Debug, Subcommand)]
pub enum FeedCmd {
    /// Print the refused messages still to retry or settle, oldest first, as
    /// JSON: each with its refusal code, receipt and refusal time, attempts, how many
    /// commits the database refused and the SQLSTATE when it is refused for that, the
    /// Registry's identities it names and the `PERSON`s it keeps split, as counts, and what of it was left out. `waiting` lists the merges and
    /// pseudonyms that wait for `approve`, and `standing_merges` those that stand
    /// where a `PERSON` has a sign-in or a representation, with who approved each.
    /// `several_pseudonyms` lists every such `PERSON` that declares more than one
    /// pseudonym. `closed_numbers` counts the patients no number finds until the
    /// Registry was asked, and lists those that stay so. `numbers_to_give` lists who
    /// waits for a number nobody else has any more, and why. No identifier value is printed.
    List {
        /// The operator the access records name.
        #[arg(long, value_name = "NAME")]
        operator: String,
    },
    /// Put a refused message back at its arrival position once its cause is
    /// fixed, such as a `[[pix.identifier_domain]]` entry or a grant added; a
    /// running replica applies it next. Refused when a message received after
    /// it that names one of its identities was applied, refused or settled: the answer
    /// says how each patient of it is worked in.
    Retry {
        /// The message's `MessageHeader.id`.
        message_id: String,
        /// The operator the access record names.
        #[arg(long, value_name = "NAME")]
        operator: String,
    },
    /// Approve a merge or a pseudonym that waits because a `PERSON` of it has a sign-in
    /// or a representation, or confirm merges that stand although nobody was asked. Without
    /// `--yes` it prints both `PERSON`s, the records concerned, whom the approval opens them
    /// for and closes them to, what holds until then and a `digest` of it all, and approves
    /// nothing. With `--yes` and that digest a running replica asks the Registry once more
    /// and works it in. When a record, a number or somebody who reaches the records came or
    /// went since, nothing is approved and the new state is printed.
    ///
    /// A merge that stands moves nothing when it is confirmed: its `PERSON` can be given a
    /// sign-in or a representative again. `--applied-until` confirms every one applied until
    /// then, for a hospital that checked its merges in its own index; it prints how many.
    Approve {
        /// The `id` under `waiting` or `standing_merges` in `list`.
        #[arg(
            required_unless_present = "applied_until",
            conflicts_with = "applied_until"
        )]
        id: Option<uuid::Uuid>,
        /// Confirm every merge nobody confirmed that was applied until this moment (RFC 3339).
        #[arg(long, value_name = "TIMESTAMP")]
        applied_until: Option<jiff::Timestamp>,
        /// Why a merge that stands is right, 1 to 1000 characters naming no identifier.
        #[arg(long, value_name = "TEXT")]
        reason: Option<String>,
        /// Approve what was printed with this `digest`.
        #[arg(long, value_name = "DIGEST")]
        yes: Option<String>,
        /// The operator the approval and the access record name.
        #[arg(long, value_name = "NAME")]
        operator: String,
    },
    /// Read every patient the feed tied to a `PERSON` back from the Registry, for
    /// changes the feed cannot tell of: a message passed over at the Registry, or a
    /// subscription switched off and on again within a minute. A running replica
    /// begins within a minute; `list` says how far it is.
    ReadBack {
        /// The operator the access record names.
        #[arg(long, value_name = "NAME")]
        operator: String,
    },
    /// Open the closed numbers of a `PERSON`, each look-up by which finds the record again.
    /// The Registry is asked at once. They open when it gives them to this patient, or on
    /// your reason when no answer comes, and `to_check` says what you have to check then. A
    /// number of somebody else is told first: run it again once you checked it.
    OpenNumbers {
        /// The container id of the `PERSON`, `person` in the list.
        person: uuid::Uuid,
        /// Why, 1 to 1000 characters naming no identifier.
        #[arg(long, value_name = "TEXT")]
        reason: String,
        /// The operator the row and the access record name.
        #[arg(long, value_name = "NAME")]
        operator: String,
    },
    /// Close a refused message without applying it: `discard` keeps its
    /// splits, `lift-splits` removes them so its identifiers and record
    /// subjects resolve as before the message. A discarded message may still
    /// have its splits lifted. `end-claims` is for the message that names the
    /// patients reading back found no answer for. It asks the Registry about each
    /// of them, prints which would wait for no number of another one any more, why
    /// the others wait on, and a `digest` of it all, and writes nothing. With
    /// `--yes` and that digest it asks once more and ends what was printed, only
    /// for whom the Registry answers that it has them not in use.
    Settle {
        /// The message's `MessageHeader.id`.
        message_id: String,
        /// `discard`, `lift-splits` or `end-claims`.
        #[arg(long, value_name = "DECISION")]
        decision: String,
        /// For `end-claims`: end what was printed with this `digest`.
        #[arg(long, value_name = "DIGEST")]
        yes: Option<String>,
        /// Why, 1 to 1000 characters naming no identifier.
        #[arg(long, value_name = "TEXT")]
        reason: String,
        /// The operator the row and the access record name.
        #[arg(long, value_name = "NAME")]
        operator: String,
    },
}

/// How often the subscription is checked once it is held.
const CHECK_EVERY: Duration = Duration::from_secs(60);

/// How long a failed check waits before the next.
const RETRY: Duration = Duration::from_secs(30);

/// The pause between two patients read back, so the Registry and the store have
/// time for their other work.
const PACE: Duration = Duration::from_millis(50);

/// How long the reading back waits before it looks again whether one is due.
const IDLE: Duration = Duration::from_secs(10);

/// Starts the subscription check, the reading back and the applier, and registers
/// the `pmir_feed` and `pmir_refused_messages` indicators in `indicators`, when `[pix]` is set.
///
/// Both compare a message with the patient identifiers, and so does the asking of the
/// Registry, so none of them starts in a store that misses those (#8881). Messages are
/// received all the same, and applied after the refill.
///
/// # Errors
/// When the `[pix.endpoint]` table does not build the ITI-94 client.
pub(crate) fn start(
    service: &Arc<FerroEhrService>,
    config: &ferroehr::config::FerroEhrConfig,
    indicators: &mut Vec<Arc<dyn HealthIndicator>>,
) -> anyhow::Result<()> {
    let Some(pix) = &config.pix else {
        return Ok(());
    };
    let subscription = registry(pix, config)?;
    if service.spawn_pmir_applier(uuid::Uuid::now_v7(), subscription.clone()) {
        tokio::spawn(read_back(Arc::clone(service), subscription.clone()));
    } else {
        tracing::error!("no message of the patient index is applied before the refill");
    }
    // NOTE: our own design (#8867), the server starts all the same: the other domains are worked in.
    for domain in service.pmir_sign_in_domains() {
        tracing::warn!(
            domain,
            "[[pix.identifier_domain]] gives this domain the DV_IDENTIFIER type of a sign-in \
             ([authz.party_binding]), so no number of it is written: give one of them another type"
        );
    }
    tokio::spawn(keep_subscribed(Arc::clone(service), subscription));
    indicators.push(Arc::new(FeedHealth::new(Arc::clone(service))));
    indicators.push(Arc::new(RefusedMessagesHealth::new(
        Arc::clone(service),
        pix.refused_degraded_at,
    )));
    Ok(())
}

/// The Patient Identity Registry of `pix`, as its subscriber and the one who asks it.
///
/// # Errors
/// When `[server]` names no public address, or `[pix.endpoint]` does not build the client.
fn registry(
    pix: &ferroehr::service::demographic::identity_feed::config::PixConfig,
    config: &ferroehr::config::FerroEhrConfig,
) -> anyhow::Result<Subscription> {
    let root = config
        .server
        .public_root()
        .context("[pix] needs [server] public_base_url")?;
    Subscription::new(pix, &root.at(FEED_PATH))
        .context("building the ITI-94 subscriber of [pix.endpoint]")
}

/// Runs one `ferroehr pmir …` subcommand as its operator, with the configured
/// audit trail recording each act, and prints its answer.
///
/// # Errors
/// The configuration does not load or validate, the decision is unknown, the
/// store refuses, or the act is refused (no such message, not refused,
/// superseded, no such merge or document, one that cannot be moved, or a reason
/// out of bounds).
#[expect(
    clippy::print_stdout,
    reason = "the pmir subcommands' PURPOSE is console output \
              (.claude/rules/reliability.md §tools)"
)]
pub async fn run(
    cmd: &PmirCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let cmd = match cmd {
        PmirCmd::Undone(cmd) => return undone::run(cmd, file, sets).await,
        PmirCmd::Doubt(cmd) => return doubt::run(cmd, file, sets).await,
        PmirCmd::Feed(cmd) => cmd,
    };
    let config = ferroehr::config::load(file, sets)?;
    config.validate()?;
    let registry = match (&config.pix, cmd) {
        (Some(pix), FeedCmd::OpenNumbers { .. } | FeedCmd::Settle { .. }) => {
            Some(registry(pix, &config)?)
        }
        _ => None,
    };
    let pools = crate::pools::connect(&config, crate::pools::Opening::OneShot).await?;
    let journals = crate::withdrawals::even(&config, &pools).await?;
    let (sender, handle) =
        crate::start_audit(&config.audit_section(), &pools.clinical, &pools.audit).await?;
    let mut service = FerroEhrService::new(&pools)
        .with_system_id(config.api.system_id())
        .with_basic_issuer(config.api.basic_issuer());
    if let Some(sender) = sender {
        service = service.with_audit(sender);
    }
    let answer = Box::pin(act(&service, cmd, registry.as_ref())).await;
    crate::withdrawals::copied(journals.as_ref()).await;
    drop(service);
    if let Some(handle) = handle {
        handle.shutdown(crate::AUDIT_STOP_TIMEOUT).await;
    }
    println!("{}", answer?);
    Ok(())
}

/// Runs `cmd` on `service` as its operator, which asks `registry`; the JSON answer.
///
/// # Errors
/// As [`run`].
async fn act(
    service: &FerroEhrService,
    cmd: &FeedCmd,
    registry: Option<&Subscription>,
) -> anyhow::Result<String> {
    let (FeedCmd::List { operator }
    | FeedCmd::ReadBack { operator }
    | FeedCmd::OpenNumbers { operator, .. }
    | FeedCmd::Approve { operator, .. }
    | FeedCmd::Retry { operator, .. }
    | FeedCmd::Settle { operator, .. }) = cmd;
    anyhow::ensure!(!operator.trim().is_empty(), "--operator names the operator");
    let account = os_account()?;
    with_committer(
        Some(committer(operator, &account, service.basic_issuer())),
        async {
            match cmd {
                FeedCmd::List { .. } => {
                    let listed = service.pmir_refused().await.context("listing")?;
                    Ok::<_, anyhow::Error>(serde_json::to_string_pretty(&listed)?)
                }
                FeedCmd::Retry { message_id, .. } => {
                    let retried = service.pmir_retry(message_id).await.context("retrying")?;
                    Ok(serde_json::to_string_pretty(&retried)?)
                }
                FeedCmd::Approve {
                    id,
                    applied_until,
                    reason,
                    yes,
                    ..
                } => {
                    approve(
                        service,
                        (*id, *applied_until),
                        yes.as_deref(),
                        reason.as_deref(),
                    )
                    .await
                }
                FeedCmd::ReadBack { .. } => {
                    let standing = service.pmir_read_back().await.context("reading back")?;
                    Ok(serde_json::to_string_pretty(&standing)?)
                }
                FeedCmd::OpenNumbers { person, reason, .. } => {
                    let opened = service
                        .pmir_open_numbers(*person, reason, registry)
                        .await
                        .context("opening the numbers")?;
                    Ok(serde_json::to_string_pretty(&opened)?)
                }
                FeedCmd::Settle {
                    message_id,
                    decision,
                    yes,
                    reason,
                    ..
                } => {
                    let decision = Decision::of(decision).with_context(|| {
                        format!(
                            "--decision {decision:?} is none of discard, lift-splits and end-claims"
                        )
                    })?;
                    if decision == Decision::EndClaims {
                        return end_claims(service, message_id, yes.as_deref(), reason, registry)
                            .await;
                    }
                    anyhow::ensure!(yes.is_none(), "--yes is for --decision end-claims");
                    let settled = service
                        .pmir_settle(message_id, decision, reason)
                        .await
                        .context("settling")?;
                    Ok(serde_json::to_string_pretty(&settled)?)
                }
            }
        },
    )
    .await
}

/// Prints which claims `end-claims` would end for the message `message_id`, as `registry`
/// answers, or ends them as they were printed with the digest `yes`; the JSON answer.
async fn end_claims(
    service: &FerroEhrService,
    message_id: &str,
    yes: Option<&str>,
    reason: &str,
    registry: Option<&Subscription>,
) -> anyhow::Result<String> {
    let registry = registry
        .context("end-claims asks the Registry about each patient, and no [pix] is configured")?;
    let Some(digest) = yes else {
        let to_end = service
            .pmir_to_end(message_id, registry)
            .await
            .context("asking the Registry")?;
        return Ok(serde_json::to_string_pretty(&to_end)?);
    };
    match service
        .pmir_end_claims(message_id, digest, reason, registry)
        .await
        .context("settling")?
    {
        Ended::Settled(settled) => Ok(serde_json::to_string_pretty(&settled)?),
        Ended::Changed(to_end) => anyhow::bail!(
            "nothing is ended: this is not what was printed with that digest. It stands so by \
             now:\n{}",
            serde_json::to_string_pretty(&to_end)?
        ),
    }
}

/// Prints what waits as the id, or the merges that stand, or approves them as they were printed
/// with the digest `yes`; the JSON answer.
async fn approve(
    service: &FerroEhrService,
    (id, until): (Option<uuid::Uuid>, Option<jiff::Timestamp>),
    yes: Option<&str>,
    reason: Option<&str>,
) -> anyhow::Result<String> {
    let which = match (id, until) {
        (Some(id), _) => match service.pmir_waiting_one(id).await {
            Ok(waiting) => {
                anyhow::ensure!(reason.is_none(), "--reason is for a merge that stands");
                return match yes {
                    Some(digest) => approve_waiting(service, id, digest).await,
                    None => Ok(serde_json::to_string_pretty(&waiting)?),
                };
            }
            Err(ServiceError::NotFound(_)) => Which::One(id),
            Err(error) => return Err(error).context("reading"),
        },
        (None, Some(until)) => Which::Until(until),
        (None, None) => anyhow::bail!("name an id or --applied-until"),
    };
    let Some(digest) = yes else {
        let merges = service.pmir_to_confirm(which).await.context("reading")?;
        return Ok(serde_json::to_string_pretty(&merges)?);
    };
    let reason = reason.context("--reason says why the merge is right")?;
    match service
        .pmir_confirm(which, digest, reason)
        .await
        .context("confirming")?
    {
        Outcome::Confirmed(confirmed) => Ok(serde_json::to_string_pretty(&confirmed)?),
        Outcome::Changed(merges) => anyhow::bail!(
            "nothing is confirmed: this is not what was printed with that digest. It stands so by \
             now:\n{}",
            serde_json::to_string_pretty(&merges)?
        ),
    }
}

/// Approves what waits as `id`, as it was printed with `digest`; the JSON answer.
async fn approve_waiting(
    service: &FerroEhrService,
    id: uuid::Uuid,
    digest: &str,
) -> anyhow::Result<String> {
    match service
        .pmir_approve(id, digest)
        .await
        .context("approving")?
    {
        Decided::Approved(approved) => Ok(serde_json::to_string_pretty(&approved)?),
        Decided::Changed(waiting) => anyhow::bail!(
            "nothing is approved: {id} is not what was printed with that digest. It stands so by \
             now:\n{}",
            serde_json::to_string_pretty(&waiting)?
        ),
    }
}

/// Checks the subscription now and every [`CHECK_EVERY`], every [`RETRY`]
/// while a check fails.
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel; it ends when the runtime \
              drops it, and `-> !` cannot be spawned on stable"
)]
async fn keep_subscribed(service: Arc<FerroEhrService>, subscription: Subscription) {
    loop {
        let wait = match service.pmir_subscribe(&subscription).await {
            Ok(outcome) => {
                tracing::info!(?outcome, "the PMIR subscription is checked");
                CHECK_EVERY
            }
            Err(error) => {
                tracing::warn!(
                    error = %ferroehr::error::ErrorChain::new(&error),
                    "the PMIR subscription could not be checked; it is checked again"
                );
                RETRY
            }
        };
        tokio::time::sleep(wait).await;
    }
}

/// Reads the tied patients back whenever the feed was stopped, one every
/// [`PACE`], looking every [`IDLE`] whether it is due and waiting [`RETRY`] while
/// the Registry does not answer.
#[expect(
    clippy::infinite_loop,
    reason = "a detached background task with no shutdown channel; it ends when the runtime \
              drops it, and `-> !` cannot be spawned on stable"
)]
async fn read_back(service: Arc<FerroEhrService>, registry: Subscription) {
    loop {
        let wait = match Box::pin(service.pmir_read_back_next(&registry)).await {
            Ok(ReadBack::Read) => PACE,
            Ok(ReadBack::Idle | ReadBack::Busy) => IDLE,
            Err(error) => {
                tracing::warn!(
                    error = %ferroehr::error::ErrorChain::new(&error),
                    "a tied patient could not be read back; it is read again"
                );
                RETRY
            }
        };
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::sync::{Arc, Mutex};

    use ferroehr::config::FerroEhrConfig;
    use ferroehr::db::domain::DomainPools;
    use ferroehr::service::FerroEhrService;
    use ferroehr::service::demographic::identity_feed::config::IdentifierDomain;
    use tracing::field::{Field, Visit};
    use tracing::span;

    /// The fields of each warning, one line for each.
    #[derive(Clone, Default)]
    struct Warnings(Arc<Mutex<String>>);

    impl tracing::Subscriber for Warnings {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() == tracing::Level::WARN
        }
        fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }
        fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
        fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut said = self.0.lock().expect("the lines");
            event.record(&mut Line(&mut said));
            said.push('\n');
        }
        fn enter(&self, _: &span::Id) {}
        fn exit(&self, _: &span::Id) {}
    }

    /// Writes each field into a line.
    struct Line<'a>(&'a mut String);

    impl Visit for Line<'_> {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            write!(self.0, "{field}={value:?} ").expect("a line");
        }
    }

    /// The server starts where a patient number's domain has the type of a sign-in, and
    /// its one warning names that domain and no other (#8867).
    #[tokio::test]
    async fn a_start_warns_of_a_patient_domain_with_the_type_of_a_sign_in() {
        let db = testkit::db().await.expect("testkit database");
        let config: FerroEhrConfig = serde_json::from_str(
            r#"{"server": {"public_base_url": "https://cdr.example"},
                "pix": {"endpoint": {"url": "https://pix.example/fhir"},
                        "feed_issuer": "https://as.example", "feed_client_id": "ferropix"}}"#,
        )
        .expect("a configuration");
        let mapping = config
            .authz
            .party_binding
            .sections()
            .binding_mapping(&[], "ADMIN")
            .expect("the shipped mapping compiles");
        let sign_in = mapping.sign_in_types();
        let domain = |system: &str, kind: &str| IdentifierDomain {
            system: system.to_owned(),
            identifier_type: kind.to_owned(),
        };
        let service = FerroEhrService::new(&DomainPools::from_shared(&db.pool()))
            .with_binding_mapping(mapping)
            .with_pmir_identifier_domains(&[
                domain("urn:oid:2.999.4.1", &sign_in[0]),
                domain("urn:oid:2.999.4.2", "NI"),
            ]);
        let warnings = Warnings::default();
        let mut indicators = Vec::new();

        tracing::subscriber::with_default(warnings.clone(), || {
            super::start(&Arc::new(service), &config, &mut indicators)
        })
        .expect("it starts");

        assert!(!indicators.is_empty(), "the feed runs");
        let said = warnings.0.lock().expect("the lines").clone();
        assert_eq!(said.lines().count(), 1, "{said}");
        assert!(said.contains("domain=\"urn:oid:2.999.4.1\""), "{said}");
        assert!(said.contains("no number of it is written"), "{said}");
    }
}
