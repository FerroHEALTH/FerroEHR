// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr recovery …`: after a restore, what was withdrawn between the
//! backup and the loss is done again from the external audit repository.
//!
//! No specification governs a restore: our own design (#8361).

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use clap::{Subcommand, ValueEnum};
use ferroehr::service::admin::recovery::record::Withdrawn;
use ferroehr::service::admin::recovery::{Plan, Range, Reason};
use ferroehr::system_log::access_context::with_roles;

use crate::operator::{Operator, ids, text};

/// The list of the lost server's records, and the range it was asked for.
#[derive(Debug, Clone, clap::Args)]
pub struct Asked {
    /// The file with the audit repository's answers, one FHIR R4 `Bundle`
    /// after another; `-` reads standard input.
    #[arg(long, value_name = "FILE", default_value = "-")]
    pub record: PathBuf,
    /// The instant from which the repository was asked. It is refused when a
    /// restored store ends before it.
    #[arg(long, value_name = "INSTANT")]
    pub since: jiff::Timestamp,
    /// The moment the old server was lost. An act recorded from then on is
    /// left to a person.
    #[arg(long, value_name = "INSTANT")]
    pub lost_at: jiff::Timestamp,
    /// Accept that no restored store says where the backup ends. Without it
    /// such a store is refused.
    #[arg(long)]
    pub end_unknown: bool,
}

impl Asked {
    const fn range(&self) -> Range {
        Range {
            since: self.since,
            lost_at: self.lost_at,
            end_unknown: self.end_unknown,
        }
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
    #[derive(serde::Serialize)]
    struct Printed<'a> {
        digest: String,
        #[serde(flatten)]
        plan: &'a Plan,
    }
    let digest = plan.digest()?;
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
    let (asked, apply, operator) = match cmd {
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
                let withdrawn = Withdrawn::read(&told, source.source_id(), asked.lost_at)?;
                let closing = session.service.close_withdrawals(
                    session.identity(),
                    (&withdrawn, asked.range()),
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
            operator,
        } => (asked, apply, operator),
    };
    let told = text(&asked.record).await?;
    let plan = crate::operator::run(operator, file, sets, async |session, config| {
        let withdrawn = Withdrawn::read(&told, config.audit_section().source_id(), asked.lost_at)?;
        let plan = match apply {
            None => {
                let planning = session.service.recovery_plan(&withdrawn, asked.range());
                planning.await?
            }
            Some(digest) => {
                // A grant is a policy party, which an administrator alone ends.
                let roles = vec![config.authz.rbac.admin_role.clone()];
                let applying = session.service.apply_recovery(
                    session.identity(),
                    (&withdrawn, asked.range()),
                    digest,
                );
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
