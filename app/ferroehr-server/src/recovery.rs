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
use ferroehr::service::admin::recovery::{Plan, Reason};
use ferroehr::system_log::access_context::with_roles;

use crate::operator::{Operator, text};

/// `ferroehr recovery …` subcommands.
#[derive(Debug, Subcommand)]
pub enum RecoveryCmd {
    /// Print as JSON what was withdrawn between the backup and the loss and
    /// how each act stands on this database. It changes nothing without
    /// `--apply`. With it, it exits 0 only when nothing is left.
    Replay {
        /// The file with the audit repository's answers, one FHIR R4 `Bundle`
        /// after another; `-` reads standard input.
        #[arg(long, value_name = "FILE", default_value = "-")]
        record: PathBuf,
        /// The instant from which the repository was asked. It is refused when
        /// the restored database ends before it.
        #[arg(long, value_name = "INSTANT")]
        since: jiff::Timestamp,
        /// The moment the old server was lost. A record from then on is not
        /// one of the old server and is left out.
        #[arg(long, value_name = "INSTANT")]
        lost_at: jiff::Timestamp,
        /// Do what the plan with this `digest` says. When the plan is another
        /// one by now, nothing is done.
        #[arg(long, value_name = "DIGEST")]
        apply: Option<String>,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Close an act the plan leaves to a person. The audit trail keeps who
    /// closed it and why.
    Close {
        /// The `id` of the act in the plan.
        #[arg(value_name = "ID")]
        act: String,
        /// Why it needs nothing more.
        #[arg(long, value_enum)]
        reason: Why,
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
    let (record, since, lost_at, apply, operator) = match cmd {
        RecoveryCmd::Close {
            act,
            reason,
            operator,
        } => {
            crate::operator::run(operator, file, sets, async |session, _| {
                let closing =
                    session
                        .service
                        .close_withdrawal(session.identity(), act, (*reason).into());
                Ok(closing.await?)
            })
            .await?;
            eprintln!("closed {act}");
            return Ok(());
        }
        RecoveryCmd::Replay {
            record,
            since,
            lost_at,
            apply,
            operator,
        } => (record, *since, *lost_at, apply, operator),
    };
    let told = text(record).await?;
    let left = crate::operator::run(operator, file, sets, async |session, config| {
        let withdrawn = Withdrawn::read(&told, config.audit_section().source_id(), lost_at)?;
        let plan = match apply {
            None => {
                let planning = session.service.recovery_plan(&withdrawn, since, lost_at);
                planning.await?
            }
            Some(digest) => {
                // A grant is a policy party, which an administrator alone ends.
                let roles = vec![config.authz.rbac.admin_role.clone()];
                let applying = session.service.apply_recovery(
                    session.identity(),
                    (&withdrawn, since, lost_at),
                    digest,
                );
                with_roles(roles, Box::pin(applying)).await?
            }
        };
        println!("{}", printed(&plan)?);
        Ok(plan.left())
    })
    .await?;
    if apply.is_none() {
        eprintln!("nothing is changed: read the plan, then run this again with --apply DIGEST");
        return Ok(());
    }
    anyhow::ensure!(
        left == 0,
        "let nobody in yet: {left} acts are left. Do each as its `to_do` says or close it with \
         `ferroehr recovery close`, then run this again without --apply for a new plan"
    );
    eprintln!("nothing is left of what the record tells");
    Ok(())
}
