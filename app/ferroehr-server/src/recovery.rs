// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr recovery …`: after a restore, what was withdrawn between the
//! backup and the loss is done again from the external audit repository.
//!
//! No specification governs a restore: our own design (#8361).

use std::path::{Path, PathBuf};

use clap::Subcommand;
use ferroehr::service::admin::recovery::record::Withdrawn;
use ferroehr::service::admin::recovery::{Replayed, Standing};
use ferroehr::system_log::access_context::with_roles;
use serde::Serialize;

use crate::operator::{Operator, text};

/// `ferroehr recovery …` subcommands.
#[derive(Debug, Subcommand)]
pub enum RecoveryCmd {
    /// Do again what was withdrawn between the backup and the loss, and print
    /// how each act stands as JSON. It exits 0 only when nothing is left for a
    /// person and `--heard-until` accepts the last instant the record covers.
    /// It can be run again at any time.
    Replay {
        /// The file with the audit repository's answers, one FHIR R4 `Bundle`
        /// after another; `-` reads standard input.
        #[arg(long, value_name = "FILE", default_value = "-")]
        record: PathBuf,
        /// The instant from which the repository was asked. It is refused when
        /// the restored database ends before it.
        #[arg(long, value_name = "INSTANT")]
        since: jiff::Timestamp,
        /// The last instant the repository heard the lost server, as an
        /// earlier run printed it: nobody can say what was withdrawn after
        /// it, and you accept that.
        #[arg(long, value_name = "INSTANT")]
        heard_until: Option<jiff::Timestamp>,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// What a replay prints.
#[derive(Serialize)]
struct Report<'a> {
    /// The newest audit record of the restored database that is no later than
    /// `heard_until`: where the backup ends.
    backup_ends: Option<String>,
    heard_until: String,
    records_of_other_systems: usize,
    acts: &'a [Replayed],
}

/// Refuses a record that was asked for from a later instant than the backup
/// ends: what was withdrawn between the two is in neither.
///
/// # Errors
/// `since` is later than `backup_ends`.
pub fn covers(since: jiff::Timestamp, backup_ends: Option<jiff::Timestamp>) -> anyhow::Result<()> {
    if let Some(ends) = backup_ends {
        anyhow::ensure!(
            since <= ends,
            "the restored database ends at {ends} and the repository was asked from {since}: \
             nobody has looked at what was withdrawn between them. Ask it again from {ends}; \
             nothing is done"
        );
    }
    Ok(())
}

/// Whether the withdrawals of the lost server are all done again: none is
/// left for a person, and the operator accepts by its instant the silence
/// after `heard_until`.
///
/// # Errors
/// What is left, in words.
pub fn whole(
    by_hand: usize,
    heard_until: jiff::Timestamp,
    accepted: Option<jiff::Timestamp>,
) -> anyhow::Result<()> {
    let mut left = Vec::new();
    if by_hand > 0 {
        left.push(format!(
            "{by_hand} acts are left for a person, each with what to do under `to_do`. Do them \
             and run this again"
        ));
    }
    if accepted != Some(heard_until) {
        left.push(format!(
            "The repository heard the lost server until {heard_until}, and nobody can say what \
             was withdrawn after it. If you accept that, run this again with --heard-until \
             {heard_until}"
        ));
    }
    anyhow::ensure!(left.is_empty(), "let nobody in yet. {}", left.join(". "));
    Ok(())
}

/// Runs one `ferroehr recovery …` subcommand.
///
/// # Errors
/// A record that does not read, lacks a page, is of another server or starts
/// after the backup ends; a failure of the store; an act left for a person,
/// or a silence that is not accepted.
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
    let RecoveryCmd::Replay {
        record,
        since,
        heard_until,
        operator,
    } = cmd;
    let told = text(record).await?;
    let (until, by_hand) = crate::operator::run(operator, file, sets, async |session, config| {
        let withdrawn = Withdrawn::read(&told, config.audit_section().source_id())?;
        let ends = session.service.backup_ends(withdrawn.heard_until).await?;
        covers(*since, ends)?;
        // A grant is a policy party, which an administrator alone ends.
        let roles = vec![config.authz.rbac.admin_role.clone()];
        let replaying = session
            .service
            .replay_withdrawals(session.identity(), &withdrawn);
        let acts = with_roles(roles, Box::pin(replaying)).await?;
        let report = Report {
            backup_ends: ends.map(|ends| ends.to_string()),
            heard_until: withdrawn.heard_until.to_string(),
            records_of_other_systems: withdrawn.of_others,
            acts: &acts,
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
        let by_hand = acts
            .iter()
            .filter(|act| act.standing == Standing::ByHand)
            .count();
        Ok((withdrawn.heard_until, by_hand))
    })
    .await?;
    whole(by_hand, until, *heard_until)?;
    eprintln!("what was withdrawn until {until} is withdrawn again");
    Ok(())
}
