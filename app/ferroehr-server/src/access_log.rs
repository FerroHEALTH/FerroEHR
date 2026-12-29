// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access log's checkpoints, verification and transfer on the server
//! (#5129).
//!
//! The keyring is the one `[record.signing]` configures: with an `OpenPGP`
//! key in it every append of the access log ends with a signed checkpoint
//! (#5704), and without one nothing is sealed (#5562). No openEHR spec
//! governs log signing: our own design.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use clap::Subcommand;
use ferroehr::access_log::checkpoint::Checkpoints;
use ferroehr::access_log::publish::Publication;
use ferroehr::access_log::transfer::{ImportRecord, LogExport};
use ferroehr::config::FerroEhrConfig;
use ferroehr::support::today_utc;
use ferroehr::system_log::store::chains::AuditChainFinding;
use ferroehr::versioning::signature::signer::Signer;
use ferroehr::versioning::signature::trust::TrustedCertificates;
use sqlx::PgPool;

use crate::operator::{Operator, text};

mod erase;

/// `ferroehr access-log …` subcommands.
#[derive(Debug, Subcommand)]
pub enum AccessLogCmd {
    /// The log as a whole.
    #[command(flatten)]
    Log(LogCmd),
    /// Replace an entry by its tombstone before its retention ends, on the
    /// ground of the law that orders it, and print the tombstone. It cannot be
    /// undone. The log names the erasure and who ran it.
    Erase {
        /// The file with the erasure, a JSON object of `uid`, the entry's, and
        /// `grounds`, one or more `DV_CODED_TEXT` naming the provisions that
        /// order it; `-` reads standard input. The log shows the grounds, so
        /// they name no person.
        #[arg(long, value_name = "FILE", default_value = "-")]
        input: PathBuf,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// The subcommands on the log as a whole.
#[derive(Debug, Subcommand)]
pub enum LogCmd {
    /// Print the checkpoint of the head of the access log, sealing it with the
    /// keyring's key when no append sealed it.
    Checkpoint,
    /// Verify the access log against its newest checkpoint, or the one in
    /// `--checkpoint`, and print every finding. Exits non-zero when the log
    /// does not verify.
    Verify {
        /// A checkpoint kept outside this system, as the JSON
        /// `ferroehr access-log checkpoint` printed.
        #[arg(long, value_name = "FILE")]
        checkpoint: Option<PathBuf>,
    },
    /// Export one EHR's access log, with the checkpoint it verifies against,
    /// for the EHR's transfer to another system.
    Export {
        /// The EHR whose log is exported.
        #[arg(long, value_name = "EHR_ID")]
        ehr_id: String,
        /// Where to write the export; `-` or unset writes it to stdout.
        #[arg(long, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// Import an EHR's access log another system exported, verified against
    /// its checkpoint and `[audit.access_log] trusted_key_files`, and record
    /// the import as an entry of this system's log.
    Import {
        /// The export to import.
        #[arg(long, value_name = "FILE")]
        input: PathBuf,
    },
}

/// The access log over `pool`, signing with `signer` and trusting the
/// configured certificates.
///
/// # Errors
/// A trusted certificate that does not read.
pub fn build(
    config: &FerroEhrConfig,
    pool: PgPool,
    signer: Arc<Signer>,
) -> anyhow::Result<Checkpoints> {
    let section = &config.audit.access_log;
    let trusted = TrustedCertificates::load(&section.trusted_key_files)
        .context("reading [audit.access_log] trusted_key_files")?;
    Ok(Checkpoints::new(
        pool,
        config.api.system_id().to_owned(),
        signer,
        Arc::new(trusted),
    ))
}

/// Start the publication of the access log's checkpoints: to the directory
/// and to the external witness, whichever are configured.
///
/// # Errors
/// An `[audit.access_log.witness]` table that builds no client.
pub fn spawn_schedule(
    config: &FerroEhrConfig,
    checkpoints: &Checkpoints,
) -> anyhow::Result<Publication> {
    let section = &config.audit.access_log;
    let witness = section
        .witness
        .as_ref()
        .map(ferroehr::access_log::witness::Witness::new)
        .transpose()
        .context("building the [audit.access_log.witness] client")?;
    let publication = Publication::new(section.publish_directory.clone(), witness);
    if !checkpoints.seals() {
        tracing::info!("no OpenPGP key in the keyring: the access log is not sealed");
        return Ok(publication);
    }
    if publication.publishes() {
        if let Some(directory) = publication.directory() {
            tracing::info!(
                directory = %directory.display(),
                "access-log checkpoints published outside the database"
            );
        }
        if publication.witness().is_some() {
            tracing::info!("access-log checkpoints deposited with the external witness");
        }
        drop(tokio::spawn(ferroehr::access_log::publish::scheduled(
            publication.clone(),
            checkpoints.clone(),
            ferroehr::access_log::publish::INTERVAL,
        )));
    } else {
        tracing::warn!(
            "access-log checkpoints are not published outside the database: removing the \
             newest entries goes undetected; set [audit.access_log] publish_directory or \
             [audit.access_log.witness]"
        );
    }
    Ok(publication)
}

/// Run one `ferroehr access-log …` subcommand.
///
/// # Errors
/// The configuration does not load, the database or the keyring fails, the
/// log does not verify, an erasure is refused, or a file does not read or write.
#[expect(
    clippy::print_stdout,
    reason = "the access-log subcommands' PURPOSE is console output \
              (.claude/rules/reliability.md §tools)"
)]
pub async fn run(
    cmd: &AccessLogCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let cmd = match cmd {
        AccessLogCmd::Erase { input, operator } => {
            return erase::run(&text(input).await?, operator, file, sets).await;
        }
        AccessLogCmd::Log(cmd) => cmd,
    };
    let config = ferroehr::config::load(file, sets)?;
    config.validate()?;
    let signer =
        Arc::new(Signer::from_config(&config.record.signing).context("initialising the keyring")?);
    let pools = crate::pools::connect(&config, crate::pools::Opening::OneShot).await?;
    if matches!(cmd, LogCmd::Export { .. } | LogCmd::Import { .. }) {
        // A restore brings back entries that were erased, and records of who was erased.
        crate::withdrawals::even(&config, &pools).await?;
    }
    let checkpoints = build(&config, pools.audit.clone(), signer)?;
    let outcome = match cmd {
        LogCmd::Checkpoint => match checkpoints.seal().await? {
            Some(checkpoint) => {
                println!("{}", serde_json::to_string_pretty(&checkpoint)?);
                Ok(())
            }
            None => Err(anyhow::anyhow!("the access log is empty: nothing to seal")),
        },
        LogCmd::Verify { checkpoint } => verify(&checkpoints, checkpoint.as_deref()).await,
        LogCmd::Export { ehr_id, output } => {
            let export = checkpoints.export(ehr_id).await?;
            let written = serde_json::to_string_pretty(&export)?;
            match output.as_deref() {
                None => println!("{written}"),
                Some(path) if path == Path::new("-") => println!("{written}"),
                Some(path) => tokio::fs::write(path, format!("{written}\n"))
                    .await
                    .with_context(|| format!("writing the export to {}", path.display()))?,
            }
            Ok(())
        }
        LogCmd::Import { input } => {
            let text = tokio::fs::read_to_string(input)
                .await
                .with_context(|| format!("reading the export {}", input.display()))?;
            let export: LogExport =
                serde_json::from_str(&text).context("the export does not read")?;
            let record = ImportRecord::by_operator(checkpoints.system_id(), today_utc());
            let imported = checkpoints.import(&export, record).await?;
            println!(
                "imported {} records of {} for the EHR {}, recorded as the entry {}",
                imported.records,
                imported.system_id,
                export.ehr_id,
                imported.entry.uid.value()
            );
            Ok(())
        }
    };
    pools.close().await;
    outcome
}

/// `ferroehr access-log verify`: print the verification and fail when the
/// log does not verify.
#[expect(
    clippy::print_stdout,
    reason = "the verify subcommand's PURPOSE is console output (.claude/rules/reliability.md \
              §tools)"
)]
async fn verify(checkpoints: &Checkpoints, file: Option<&Path>) -> anyhow::Result<()> {
    let given = match file {
        Some(path) => Some(
            serde_json::from_str(&kept(path, "checkpoint").await?)
                .context("the checkpoint does not read")?,
        ),
        None => None,
    };
    let verification = checkpoints.verify(given).await?;
    match &verification.checkpoint {
        Some(checkpoint) => println!(
            "checkpoint: sequence {} digest {}",
            checkpoint.sequence, checkpoint.digest
        ),
        None => println!("no checkpoint to verify against"),
    }
    for finding in &verification.findings {
        println!("finding: {finding}");
    }
    print_chain(&verification.chain);
    for finding in &verification.imported {
        println!("imported finding: {finding}");
    }
    anyhow::ensure!(verification.intact(), "the access log does not verify");
    println!("the access log verifies");
    Ok(())
}

/// The JSON text of a checkpoint or seal kept outside this system, read from
/// `path`; `what` names it in an error.
///
/// # Errors
/// The file does not read.
pub(crate) async fn kept(path: &Path, what: &str) -> anyhow::Result<String> {
    tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("reading the {what} {}", path.display()))
}

/// Print each finding of a chain's verification with its position.
#[expect(
    clippy::print_stdout,
    reason = "the verify subcommands' PURPOSE is console output (.claude/rules/reliability.md \
              §tools)"
)]
pub(crate) fn print_chain(findings: &[AuditChainFinding]) {
    for finding in findings {
        println!(
            "chain finding at {}: {}",
            finding
                .chain_seq
                .map_or_else(|| "-".to_owned(), |sequence| sequence.to_string()),
            finding.finding
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `digest` keyring holds no `OpenPGP` key, so the server boots and
    /// seals nothing (#5562).
    #[tokio::test]
    async fn a_keyring_without_a_key_boots_and_seals_nothing() {
        let config = FerroEhrConfig::default();
        let pool = PgPool::connect_lazy("postgres://localhost/unused").expect("a lazy pool");
        let checkpoints =
            build(&config, pool, Arc::new(Signer::digest_default())).expect("no key is no refusal");
        assert!(!checkpoints.seals());
    }
}
