// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr archive …`: EHRs and parties moved to archival storage and back.
//!
//! An archived object stays readable by its id and leaves AQL until it is
//! restored. Each step is all or nothing and leaves an object already where it
//! goes as it is. No openEHR spec governs archiving: our own design.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use ferroehr::service::operator::Act;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};

use crate::operator::{Operator, ids, text};

/// What an archive step moves.
#[derive(Debug, Clone, clap::Args)]
pub struct Selection {
    /// The file with the ids, one a line; `-` reads standard input.
    #[arg(long, value_name = "FILE", default_value = "-")]
    pub ids: PathBuf,
    /// Who runs it.
    #[command(flatten)]
    pub operator: Operator,
}

/// `ferroehr archive …` subcommands.
#[derive(Debug, Subcommand)]
pub enum ArchiveCmd {
    /// Move each EHR named to archival storage. It stays readable by its id
    /// and leaves AQL. An unknown id refuses the whole list.
    Ehrs(Selection),
    /// Bring each EHR named back, so AQL finds it again.
    RestoreEhrs(Selection),
    /// Move each party named, by its container id, to archival storage. A
    /// relationship's id is no party and refuses the whole list.
    Parties(Selection),
    /// Bring each party named back.
    RestoreParties(Selection),
}

/// Runs one `ferroehr archive …` subcommand and says on stderr how many it
/// moved.
///
/// # Errors
/// A list that does not read, an unknown id, or a failure of the store.
#[expect(
    clippy::print_stderr,
    reason = "the subcommand says what it did (.claude/rules/reliability.md §tools)"
)]
pub async fn run(
    cmd: &ArchiveCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let (ArchiveCmd::Ehrs(selection)
    | ArchiveCmd::RestoreEhrs(selection)
    | ArchiveCmd::Parties(selection)
    | ArchiveCmd::RestoreParties(selection)) = cmd;
    let named = text(&selection.ids).await?;
    let act = |operation| Act {
        operation,
        action: EventActionCode::Update,
        object: ObjectClass::ApplicationActivity,
        object_id: None,
    };
    let done = crate::operator::run(&selection.operator, file, sets, async |session, _| {
        let service = &session.service;
        Ok(match cmd {
            ArchiveCmd::Ehrs(_) => {
                let ids = ids(&named)?;
                let work = service.archive_ehrs(&ids);
                session.act(act("admin_archive_ehrs"), work).await?;
                format!("archived {} EHRs", ids.len())
            }
            ArchiveCmd::RestoreEhrs(_) => {
                let ids = ids(&named)?;
                let work = service.restore_archived_ehrs(&ids);
                session
                    .act(act("admin_restore_archived_ehrs"), work)
                    .await?;
                format!("restored {} EHRs", ids.len())
            }
            ArchiveCmd::Parties(_) => {
                let ids = ids(&named)?;
                let work = service.archive_parties(&ids);
                session.act(act("admin_archive_parties"), work).await?;
                format!("archived {} parties", ids.len())
            }
            ArchiveCmd::RestoreParties(_) => {
                let ids = ids(&named)?;
                let work = service.restore_archived_parties(&ids);
                session
                    .act(act("admin_restore_archived_parties"), work)
                    .await?;
                format!("restored {} parties", ids.len())
            }
        })
    })
    .await?;
    eprintln!("{done}");
    Ok(())
}
