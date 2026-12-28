// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr recovery …`: after a restore, what was withdrawn between the
//! backup and the loss is done again from the external audit repository.
//!
//! No specification governs a restore: our own design (#8361).

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use clap::{Subcommand, ValueEnum};
use ferroehr::config::FerroEhrConfig;
use ferroehr::service::admin::recovery::journal::JournalPlan;
use ferroehr::service::admin::recovery::record::Withdrawn;
use ferroehr::service::admin::recovery::{Plan, Range, Reason};
use ferroehr::system_log::access_context::with_roles;
use ferroehr::withdrawals::store::{Standing, Store};

use crate::operator::{Operator, Session, ids, text};

/// The list of the lost server's records, and the range it was asked for.
#[derive(Debug, Clone, clap::Args)]
pub struct Asked {
    /// Read the journal of `[recovery] journal_dir` in place of a list. It holds
    /// everything, so no instant is asked for.
    #[arg(long, conflicts_with_all = ["record", "since", "lost_at", "end_unknown"])]
    pub journal: bool,
    /// The file with the audit repository's answers, one FHIR R4 `Bundle`
    /// after another; `-` reads standard input.
    #[arg(long, value_name = "FILE", default_value = "-")]
    pub record: PathBuf,
    /// The instant from which the repository was asked. It is refused when a
    /// restored store ends before it.
    #[arg(long, value_name = "INSTANT", required_unless_present = "journal")]
    pub since: Option<jiff::Timestamp>,
    /// The moment the old server was lost. An act recorded from then on is
    /// left to a person.
    #[arg(long, value_name = "INSTANT", required_unless_present = "journal")]
    pub lost_at: Option<jiff::Timestamp>,
    /// Accept that no restored store says where the backup ends. Without it
    /// such a store is refused.
    #[arg(long)]
    pub end_unknown: bool,
}

impl Asked {
    fn range(&self) -> anyhow::Result<Range> {
        Ok(Range {
            since: self.since.context("--since is needed without --journal")?,
            lost_at: self
                .lost_at
                .context("--lost-at is needed without --journal")?,
            end_unknown: self.end_unknown,
        })
    }
}

/// `ferroehr recovery …` subcommands.
#[derive(Debug, Subcommand)]
pub enum RecoveryCmd {
    /// Print as JSON what was withdrawn between the backup and the loss and
    /// how each act stands on this database. It changes nothing without
    /// `--apply`. With it, it exits 0 only when nothing is left.
    Replay {
        /// The list and its range.
        #[command(flatten)]
        asked: Asked,
        /// Do what the plan with this `digest` says. When the plan is another
        /// one by now, nothing is done.
        #[arg(long, value_name = "DIGEST")]
        apply: Option<String>,
        /// Accept that the journal cannot say what was withdrawn between
        /// `silent_from` and `silent_until` of the plan.
        #[arg(long, requires_all = ["journal", "apply"])]
        accept_gap: bool,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Close acts the plan leaves to a person. The audit trail keeps who
    /// closed them and why. One id that no open act of the plan has closes
    /// none.
    Close {
        /// The file with the `id` of each act, one a line.
        #[arg(long, value_name = "FILE")]
        acts: PathBuf,
        /// Why they need nothing more.
        #[arg(long, value_enum)]
        reason: Why,
        /// The list and its range.
        #[command(flatten)]
        asked: Asked,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Begin the journal anew after it was lost, damaged or replaced by an older
    /// copy: the empty directory gets a line for every act this database still
    /// holds. The audit trail keeps who accepted that nothing says what the old
    /// journal held beside them.
    AcceptGap {
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// Why an act needs nothing more.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Why {
    /// It was done again in a way the plan does not see.
    DoneAgain,
    /// The person asked for something else since.
    ChangedSince,
    /// The change took nobody's access away.
    NothingEnded,
    /// The act was not one of this server.
    NotOurs,
}

impl From<Why> for Reason {
    fn from(why: Why) -> Self {
        match why {
            Why::DoneAgain => Self::DoneAgain,
            Why::ChangedSince => Self::ChangedSince,
            Why::NothingEnded => Self::NothingEnded,
            Why::NotOurs => Self::NotOurs,
        }
    }
}

/// The JSON text a plan is printed as, with the digest that names it.
///
/// # Errors
/// The plan does not serialise.
pub fn printed(plan: &Plan) -> anyhow::Result<String> {
    named(plan.digest()?, plan)
}

/// `plan` as JSON text under its `digest`.
fn named<P: serde::Serialize>(digest: String, plan: &P) -> anyhow::Result<String> {
    #[derive(serde::Serialize)]
    struct Printed<'a, P> {
        digest: String,
        #[serde(flatten)]
        plan: &'a P,
    }
    serde_json::to_string_pretty(&Printed { digest, plan }).context("writing the plan")
}

/// What an applied plan with nothing left says last. Changes that were only
/// counted are named, since one of them may have ended an access.
#[must_use]
pub fn last_line(plan: &Plan) -> String {
    if plan.other_changes == 0 {
        return "nothing is left of what the record tells".to_owned();
    }
    format!(
        "nothing is left of the acts listed. {} changes of persons, organisations, agents, users and \
         groups were only counted, and one may have disabled somebody: let the identity system \
         synchronise before you let anybody in",
        plan.other_changes
    )
}

/// Runs one `ferroehr recovery …` subcommand.
///
/// # Errors
/// A record that does not read, lacks a page, is of another server or starts
/// after the backup ends; a digest of another plan; a failure of the store; an
/// act left after `--apply`.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the subcommand's PURPOSE is console output (.claude/rules/reliability.md §tools)"
)]
pub async fn run(
    cmd: &RecoveryCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let (asked, apply, accept_gap, operator) = match cmd {
        RecoveryCmd::AcceptGap { operator } => return accept_gap(operator, file, sets).await,
        RecoveryCmd::Close {
            acts,
            reason,
            asked,
            operator,
        } if asked.journal => {
            let named: Vec<uuid::Uuid> = ids(&text(acts).await?)?;
            let closed = crate::operator::run(operator, file, sets, async |session, config| {
                let stores = journals(config, session).await?;
                let by = session.identity();
                let closing =
                    session
                        .service
                        .close_journal_acts(by, &stores, &named, (*reason).into());
                Ok(closing.await?)
            })
            .await?;
            eprintln!("closed {closed} acts");
            return Ok(());
        }
        RecoveryCmd::Close {
            acts,
            reason,
            asked,
            operator,
        } => {
            let named: Vec<String> = ids(&text(acts).await?)?;
            let told = text(&asked.record).await?;
            let closed = crate::operator::run(operator, file, sets, async |session, config| {
                let source = config.audit_section();
                let range = asked.range()?;
                let withdrawn = Withdrawn::read(&told, source.source_id(), range.lost_at)?;
                let closing = session.service.close_withdrawals(
                    session.identity(),
                    (&withdrawn, range),
                    &named,
                    (*reason).into(),
                );
                Ok(closing.await?)
            })
            .await?;
            eprintln!("closed {closed} acts");
            return Ok(());
        }
        RecoveryCmd::Replay {
            asked,
            apply,
            accept_gap,
            operator,
        } => (asked, apply, *accept_gap, operator),
    };
    if asked.journal {
        return replay_journal(apply.as_deref(), accept_gap, operator, file, sets).await;
    }
    let told = text(&asked.record).await?;
    let plan = crate::operator::run(operator, file, sets, async |session, config| {
        let range = asked.range()?;
        let withdrawn = Withdrawn::read(&told, config.audit_section().source_id(), range.lost_at)?;
        let plan = match apply {
            None => {
                let planning = session.service.recovery_plan(&withdrawn, range);
                planning.await?
            }
            Some(digest) => {
                // A grant is a policy party, which an administrator alone ends.
                let roles = vec![config.authz.rbac.admin_role.clone()];
                let applying =
                    session
                        .service
                        .apply_recovery(session.identity(), (&withdrawn, range), digest);
                with_roles(roles, Box::pin(applying)).await?
            }
        };
        println!("{}", printed(&plan)?);
        Ok(plan)
    })
    .await?;
    if apply.is_none() {
        eprintln!("nothing is changed: read the plan, then run this again with --apply DIGEST");
        return Ok(());
    }
    let left = plan.left();
    anyhow::ensure!(
        left == 0,
        "let nobody in yet: {left} acts are left. Do each as its `to_do` says or close it with \
         `ferroehr recovery close`, then run this again without --apply for a new plan"
    );
    eprintln!("{}", last_line(&plan));
    Ok(())
}

/// The two stores with their journals.
async fn journals(config: &FerroEhrConfig, session: &Session) -> anyhow::Result<[Store; 2]> {
    let pools = session.pools();
    crate::withdrawals::stores(config, pools)
        .await?
        .context("no journal is kept: [recovery] is not set")
}

/// Prints what the restored stores owe to their journals and, with the digest
/// of that plan, does it.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the subcommand's PURPOSE is console output (.claude/rules/reliability.md §tools)"
)]
async fn replay_journal(
    apply: Option<&str>,
    accept_gap: bool,
    operator: &Operator,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let plan: JournalPlan = crate::operator::run(operator, file, sets, async |session, config| {
        let stores = journals(config, session).await?;
        let service = &session.service;
        let plan = match apply {
            None => service.journal_plan(&stores).await?,
            Some(digest) => {
                // A grant is a policy party, which an administrator alone ends.
                let roles = vec![config.authz.rbac.admin_role.clone()];
                let by = session.identity();
                let applying = service.apply_journal(by, &stores, digest, accept_gap);
                with_roles(roles, Box::pin(applying)).await?
            }
        };
        println!("{}", named(plan.digest()?, &plan)?);
        Ok(plan)
    })
    .await?;
    if apply.is_none() {
        eprintln!("nothing is changed: read the plan, then run this again with --apply DIGEST");
        return Ok(());
    }
    let left = plan.left();
    anyhow::ensure!(
        left == 0,
        "the server does not serve yet: {left} acts are left. Do each by hand and close it with \
         `ferroehr recovery close --journal --acts FILE --reason REASON --operator NAME`, or run \
         this again without --apply for a new plan"
    );
    eprintln!("everything the journal holds is in force: the server can start");
    Ok(())
}

/// Begins the journal of each store anew that has lost its own.
#[expect(
    clippy::print_stderr,
    reason = "the subcommand's PURPOSE is console output (.claude/rules/reliability.md §tools)"
)]
async fn accept_gap(
    operator: &Operator,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    crate::operator::run(operator, file, sets, async |session, config| {
        for store in journals(config, session).await? {
            if store.standing().await? == Standing::Even {
                eprintln!("{}: the journal is whole and stays", store.name());
                continue;
            }
            let service = &session.service;
            let beginning = service.begin_journal_anew(session.identity(), &store);
            let lines = beginning.await?;
            eprintln!(
                "{}: the journal begins anew with {lines} lines. When this database was restored, \
                 what was withdrawn after its backup is in none of them: ask the audit repository \
                 before you start the server",
                store.name()
            );
        }
        Ok(())
    })
    .await
}
