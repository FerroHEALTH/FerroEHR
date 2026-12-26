// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr integrity …`: the two stored copies of each version compared,
//! and the rows AQL reads derived again from the body.
//!
//! No openEHR spec governs storage: our own design.

use std::path::Path;

use anyhow::Context as _;
use clap::Subcommand;
use ferroehr::service::admin::integrity::{StorageParityCounts, StorageParityEvent};
use ferroehr::service::operator::Act;
use ferroehr::storage::integrity::StorageParityScope;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
use uuid::Uuid;

use crate::operator::Operator;

/// Which versions a step covers, and who runs it.
#[derive(Debug, Clone, clap::Args)]
pub struct Scope {
    /// Cover only this EHR's versions.
    #[arg(long, value_name = "EHR_ID")]
    pub ehr_id: Option<Uuid>,
    /// Cover only this versioned object's versions.
    #[arg(long, value_name = "UUID")]
    pub vo_id: Option<Uuid>,
    /// Cover only this version of it.
    #[arg(long, value_name = "NUMBER", requires = "vo_id")]
    pub sys_version: Option<i32>,
    /// Cover only versions committed at or after this RFC 3339 instant.
    #[arg(long, value_name = "INSTANT")]
    pub committed_since: Option<jiff::Timestamp>,
    /// Who runs it.
    #[command(flatten)]
    pub operator: Operator,
}

impl Scope {
    /// The bounds as the service reads them.
    const fn bounds(&self) -> StorageParityScope {
        StorageParityScope {
            ehr_id: self.ehr_id,
            committed_since: self.committed_since,
            vo_id: self.vo_id,
            sys_version: self.sys_version,
        }
    }
}

/// `ferroehr integrity …` subcommands.
#[derive(Debug, Subcommand)]
pub enum IntegrityCmd {
    /// Compare each stored version's body with the rows AQL reads, and print
    /// each version whose two copies differ, one JSON object a line. Exits
    /// non-zero when one differs.
    Verify(Scope),
    /// Derive the rows of each damaged version again from its body, and print
    /// the report as JSON. A version whose body is the damaged copy is left as
    /// it is. Exits non-zero when one was.
    RebuildNodes(Scope),
}

/// Runs one `ferroehr integrity …` subcommand.
///
/// # Errors
/// A failure of the store, or damage that is found or left.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the findings are the subcommand's output (.claude/rules/reliability.md §tools)"
)]
pub async fn run(
    cmd: &IntegrityCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    match cmd {
        IntegrityCmd::Verify(scope) => {
            let counts = verify(scope, file, sets).await?;
            eprintln!(
                "read {} versions, {} of them differ",
                counts.versions_checked, counts.mismatch_count
            );
            anyhow::ensure!(
                counts.mismatch_count == 0,
                "{} versions have two copies that differ",
                counts.mismatch_count
            );
        }
        IntegrityCmd::RebuildNodes(scope) => {
            let act = act("admin_rebuild_version_nodes", EventActionCode::Update);
            let report = crate::operator::run(&scope.operator, file, sets, async |session, _| {
                let work = session.service.rebuild_version_nodes(scope.bounds());
                session.act(act, work).await.context("the rebuild")
            })
            .await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            eprintln!(
                "read {} versions, {} damaged, {} rebuilt, {} left as they are",
                report.versions_checked,
                report.versions_damaged,
                report.versions_rebuilt,
                report.versions_refused
            );
            anyhow::ensure!(
                report.is_complete(),
                "{} versions have a damaged body and were left as they are",
                report.versions_refused
            );
        }
    }
    Ok(())
}

/// What a step over the stored versions is recorded as.
const fn act(operation: &'static str, action: EventActionCode) -> Act {
    Act {
        operation,
        action,
        object: ObjectClass::ApplicationActivity,
        object_id: None,
    }
}

/// Runs the sweep over `scope`, printing each finding as it comes.
///
/// # Errors
/// A failure of the store.
#[expect(
    clippy::print_stdout,
    reason = "the findings are the subcommand's output (.claude/rules/reliability.md §tools)"
)]
async fn verify(
    scope: &Scope,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<StorageParityCounts> {
    let act = act("admin_verify_storage_parity", EventActionCode::Execute);
    crate::operator::run(&scope.operator, file, sets, async |session, _| {
        let work = async {
            let mut sweep = session.service.storage_parity_sweep(scope.bounds());
            let mut read = StorageParityCounts::default();
            while let Some(events) = sweep.next_batch().await? {
                for event in events {
                    match event {
                        StorageParityEvent::Mismatch(found) => {
                            println!("{}", serde_json::to_string(&found)?);
                        }
                        StorageParityEvent::Progress { counts }
                        | StorageParityEvent::Summary { counts, .. } => read = counts,
                    }
                }
            }
            Ok(read)
        };
        session.act(act, work).await.context("the sweep")
    })
    .await
}
