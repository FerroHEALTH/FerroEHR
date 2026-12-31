// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The process run path of the `ferroehr` binary: the command line parsed,
//! the runtime started, the job run, and the exit status a failure ends the
//! process with.
//!
//! No openEHR spec governs the process: our own design, over the family's
//! `ferrohealth_server::run` with the exit codes of `sysexits(3)`.

use std::error::Error;
use std::ffi::OsString;
use std::num::NonZeroU8;
use std::process::ExitCode;

use ferroehr::db::DbError;
use ferroehr::db::session_kept::SessionError;
use ferrohealth_server::run::{EXIT_CONFIG, Failure, Run};

use crate::Cli;

/// The stack of every runtime thread, workers and the blocking pool alike.
///
/// The AOM engine's recursive walks overflow Tokio's 2 MiB default (#3062).
const RUNTIME_THREAD_STACK_BYTES: usize = 16 * 1024 * 1024;

/// The exit code of a schema migration that could not have its lock:
/// `EX_TEMPFAIL` of `sysexits(3)`, the failure a later start may not meet.
const EXIT_MIGRATION_BLOCKED: NonZeroU8 = NonZeroU8::MIN.saturating_add(74);

/// The exit code of a sweep that found versions whose image is gone (#8703): no
/// failure of the command, and nothing a second run repairs.
const EXIT_IMAGES_MISSING: NonZeroU8 = NonZeroU8::MIN.saturating_add(2);

/// Runs the `ferroehr` binary with the command line `args`, the program name
/// included, and returns the process exit code.
pub fn main<I, T>(args: I) -> ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    Run::new("ferroehr")
        .thread_stack_size(RUNTIME_THREAD_STACK_BYTES)
        .run(args, run)
}

/// Runs the job a parsed [`Cli`] names — the whole binary behind one testable
/// seam.
///
/// # Errors
///
/// Returns the [`Failure`] of the selected subcommand: a configuration the
/// binary refuses exits [`EXIT_CONFIG`] (78, `EX_CONFIG` of `sysexits(3)`),
/// a migration that could not have its lock exits 75 (`EX_TEMPFAIL`), a sweep that
/// found versions whose image is gone exits 3, and every
/// other boot, probe or serve failure exits 1.
pub async fn run(cli: Cli) -> Result<ExitCode, Failure> {
    Box::pin(crate::dispatch(cli))
        .await
        .map(|()| ExitCode::SUCCESS)
        .map_err(failure)
}

/// The failure `error` ends the process with: [`EXIT_CONFIG`] when its cause
/// chain holds a refusal of the configuration, [`EXIT_MIGRATION_BLOCKED`] when
/// it holds a migration that could not have its lock or its turn, [`EXIT_IMAGES_MISSING`] when it
/// says that images are gone, 1 otherwise.
fn failure(error: anyhow::Error) -> Failure {
    let refused = error.chain().any(refuses_configuration);
    let blocked = error.chain().any(blocked_migration);
    let missing = error.chain().any(images_missing);
    let failure = Failure::boxed(error);
    if refused {
        failure.with_code(EXIT_CONFIG)
    } else if blocked {
        failure.with_code(EXIT_MIGRATION_BLOCKED)
    } else if missing {
        failure.with_code(EXIT_IMAGES_MISSING)
    } else {
        failure
    }
}

/// Whether `cause` is a refusal of the configuration: the loader's, the
/// semantic validation's, the `[auth]` rules', the SCIM endpoint's check, the
/// deployment profile's, or a database address whose connections do not keep
/// their session settings.
fn refuses_configuration(cause: &(dyn Error + 'static)) -> bool {
    cause.is::<ferroehr::config::loader::ConfigErrors>()
        || cause.is::<ferroehr::config::loader::ConfigError>()
        || cause.is::<ferroehr::config::auth::AuthConfigError>()
        || cause.is::<ferroehr_rest::scim::endpoint::EndpointError>()
        || cause.is::<crate::config_check::DeploymentRefused>()
        || matches!(
            cause.downcast_ref(),
            Some(DbError::Session(SessionError::NotKept { .. }))
        )
}

/// Whether `cause` is a schema migration that could not have its lock or its turn.
fn blocked_migration(cause: &(dyn Error + 'static)) -> bool {
    matches!(
        cause.downcast_ref(),
        Some(DbError::MigrationBlocked { .. } | DbError::TurnHeld(_))
    )
}

/// Whether `cause` says that a sweep found versions whose image is gone.
fn images_missing(cause: &(dyn Error + 'static)) -> bool {
    cause.is::<crate::db_cmd::MissingImages>()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sweep that found images gone is told apart from one that failed, by its status.
    #[test]
    fn a_sweep_that_found_images_gone_exits_3() {
        let error = anyhow::Error::new(crate::db_cmd::MissingImages(2));
        assert_eq!(failure(error).code().get(), 3);
    }

    /// A start whose migration could not have its lock is told apart from every
    /// other failure by its status, 75.
    #[test]
    fn a_blocked_migration_exits_75() {
        let blocked = DbError::MigrationBlocked {
            migration: "clinical/0032".to_owned(),
            waited: ferroehr::db::lock_wait::Waited(None),
            source: sqlx::migrate::MigrateError::Dirty(32),
        };
        let error = anyhow::Error::new(blocked).context("preparing the database schema");
        assert_eq!(failure(error).code().get(), 75);
        assert_eq!(failure(anyhow::anyhow!("another failure")).code().get(), 1);
    }

    /// A preparation whose turn did not come is a failure a later start may not meet.
    #[test]
    fn a_turn_that_did_not_come_exits_75() {
        let held = DbError::from(ferroehr::db::preparation_turn::TurnHeld {
            holder: Some(7),
            waited: ferroehr::db::preparation_turn::TURN,
        });
        let error = anyhow::Error::new(held).context("applying migrations");
        assert_eq!(failure(error).code().get(), 75);
    }

    /// A database address that cannot serve is a configuration to change, and one
    /// that did not answer is a failure to try again.
    #[test]
    fn a_connection_that_loses_its_settings_exits_78() {
        let key = || "[database] url".to_owned();
        let refused = DbError::from(SessionError::NotKept { key: key() });
        let error = anyhow::Error::new(refused).context("preparing the database schema");
        assert_eq!(failure(error).code().get(), 78);
        let silent = DbError::from(SessionError::Unanswered {
            key: key(),
            limit: std::time::Duration::from_secs(30),
        });
        assert_eq!(failure(anyhow::Error::new(silent)).code().get(), 1);
    }
}
