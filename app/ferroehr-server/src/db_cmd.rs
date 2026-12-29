// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr db …`: the schema steps a least-privilege deployment runs out of
//! band, and the erasure of the instance.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use clap::Subcommand;
use ferroehr::db;
use ferroehr::decommission::{Decommission, Erasure};
use ferroehr::telemetry::{self, build_info::BuildInfo};

/// `ferroehr db …` subcommands.
///
/// These exist so a least-privilege deployment can separate the two database
/// identities: `migrate` runs under the migrator DSN as a one-shot step
/// (a Kubernetes Job, an init container, a CI/CD stage), and the server then
/// boots with `[database] migrations = "verify"` under a DSN with no DDL rights at all.
#[derive(Debug, Subcommand)]
pub enum DbCmd {
    /// Apply the embedded migrations and exit; the DSN must hold DDL rights.
    Migrate,
    /// Verify, without issuing any DDL, that the database carries exactly this
    /// build's migrations; exit 0 when it does, 1 otherwise.
    Verify,
    /// Permanently erase every piece of data and every setting this instance
    /// stores: the multimedia blobs, then every schema the migrations create.
    ///
    /// Without `--confirm` it erases nothing: it prints what it would erase and
    /// the value `--confirm` must carry, and exits 1. Run it with every server
    /// stopped; the DSN must own the schemas.
    Erase {
        /// The instance to erase, as the run without `--confirm` prints it: the
        /// stored instance id, or the clinical database's name when the
        /// database stores no instance id.
        #[arg(long, value_name = "INSTANCE")]
        confirm: Option<String>,
    },
    /// Delete every multimedia blob no stored version references and that is
    /// older than `[record.multimedia] orphan_grace`: the blobs commits that
    /// failed after their upload left behind.
    ///
    /// Without `--apply` it deletes nothing and prints what it would delete.
    /// It can run while servers serve: a blob younger than the grace period is
    /// always kept.
    ///
    /// It also counts the places in stored versions that name a blob the store
    /// does not hold, and changes nothing about them. With `--list` it writes them
    /// to a file and exits 3 when there is one.
    SweepBlobs {
        /// Delete the orphans instead of listing them.
        #[arg(long)]
        apply: bool,
        /// Write each stored version whose blob is gone, with its EHR and the place
        /// in the document, to this new file. It names records: keep it as you keep them.
        #[arg(long, value_name = "FILE")]
        list: Option<PathBuf>,
    },
}

/// Stored versions name images the object store does not hold (#8703), which ends the
/// command with a status of its own.
#[derive(Debug)]
pub struct MissingImages(pub(crate) usize);

impl std::fmt::Display for MissingImages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} place(s) in stored versions name an image that the object store does not hold",
            self.0
        )
    }
}

impl std::error::Error for MissingImages {}

/// `ferroehr db migrate` / `verify` / `erase`, the out-of-band schema steps.
///
/// `migrate` and `verify` validate the `[database]` table alone, since a
/// schema step runs with the migrator DSN and nothing else; `erase` and
/// `sweep-blobs` read more of the tree and validate all of it.
///
/// # Errors
/// The configuration does not load or validate, telemetry does not start, or
/// the selected step fails.
pub async fn run(
    cmd: &DbCmd,
    config_path: Option<&Path>,
    overrides: &[(String, String)],
) -> anyhow::Result<()> {
    let config = ferroehr::config::load(config_path, overrides)?;
    match cmd {
        DbCmd::Migrate | DbCmd::Verify => config.validate_database()?,
        DbCmd::Erase { .. } | DbCmd::SweepBlobs { .. } => config.validate()?,
    }
    let build_info = BuildInfo::for_profile(config.deployment.spec_profile);
    let telemetry = telemetry::init(
        &config.telemetry,
        config.management.flame_file.as_deref(),
        &build_info,
    )
    .context("initialising telemetry")?;

    // Every subcommand reads the schema on the migration DSN
    // (`[database] migrate_url`, falling back to `[database] url`), which is the
    // credential that can reach every schema when the runtime ones each hold
    // one pseudonymisation domain.
    let outcome = match cmd {
        DbCmd::Migrate => db::apply_schema(&config.database)
            .await
            .context("applying migrations"),
        DbCmd::Verify => crate::verify_schema_and_isolation(&config).await,
        DbCmd::Erase { confirm } => erase_instance(&config, confirm.as_deref()).await,
        DbCmd::SweepBlobs { apply, list } => sweep_blobs(&config, *apply, list.as_deref()).await,
    };
    telemetry.shutdown().await;
    outcome
}

/// `ferroehr db erase`: without a confirmation, prints what an erasure would
/// remove and fails; with one, erases and prints what it removed.
///
/// # Errors
/// The dry run (nothing erased), a confirmation that does not name this
/// instance, an unreachable blob store, or a database failure.
#[expect(
    clippy::print_stdout,
    reason = "the db erase subcommand's PURPOSE is console output \
              (.claude/rules/reliability.md §tools)"
)]
async fn erase_instance(
    config: &ferroehr::config::FerroEhrConfig,
    confirm: Option<&str>,
) -> anyhow::Result<()> {
    let decommission = Decommission::from_config(config)?;
    let Some(confirm) = confirm else {
        let inventory = decommission.inventory().await?;
        if inventory.is_empty() {
            println!("nothing to erase: no database holds a FerroEHR schema and no blob is stored");
            return Ok(());
        }
        println!("`ferroehr db erase --confirm` would permanently delete:");
        if let Some(blobs) = &inventory.blobs {
            println!(
                "  {} multimedia blob(s) in bucket `{}`",
                blobs.objects, blobs.bucket
            );
        }
        for database in &inventory.databases.databases {
            println!(
                "  database `{}`: schemas {}",
                database.database,
                schema_list(&database.schemas)
            );
        }
        match inventory.databases.instance_id {
            Some(id) => println!("instance id: {id}"),
            None => println!("instance id: none stored"),
        }
        let token = inventory
            .confirmation()
            .context("no database holds the clinical domain")?;
        println!("to erase, run: ferroehr db erase --confirm {token}");
        anyhow::bail!("dry run: nothing was erased");
    };
    match decommission.erase(confirm).await? {
        Erasure::NothingToErase => {
            println!("nothing to erase: no database holds a FerroEHR schema and no blob is stored");
        }
        Erasure::Erased {
            databases,
            blobs_deleted,
        } => {
            if let Some(count) = blobs_deleted {
                println!("deleted {count} multimedia blob(s)");
            }
            for database in &databases {
                println!(
                    "database `{}`: dropped schemas {}",
                    database.database,
                    schema_list(&database.schemas)
                );
            }
            println!(
                "erased. The database roles, the databases themselves, backups, WAL archives, \
                 replicas and configuration files are not touched by this command"
            );
        }
    }
    Ok(())
}

/// `a, b, c`, or `none`.
fn schema_list(schemas: &[&str]) -> String {
    if schemas.is_empty() {
        "none".to_owned()
    } else {
        schemas.join(", ")
    }
}

/// `ferroehr db sweep-blobs`: lists, and with `apply` deletes, the blobs no
/// stored version references.
///
/// # Errors
/// No blob store configured, a database or blob store failure, a list that cannot be
/// written, and [`MissingImages`] when the list names a version.
#[cfg(feature = "multimedia")]
#[expect(
    clippy::print_stdout,
    reason = "the db sweep-blobs subcommand's PURPOSE is console output \
              (.claude/rules/reliability.md §tools)"
)]
async fn sweep_blobs(
    config: &ferroehr::config::FerroEhrConfig,
    apply: bool,
    list: Option<&Path>,
) -> anyhow::Result<()> {
    use ferroehr::extensions::multimedia::sweep::Sweep;

    let engine = ferroehr::extensions::multimedia::engine_from_config(&config.record.multimedia)
        .context("building the multimedia blob store")?
        .context("[record.multimedia] names no blob store, so there is nothing to sweep")?;
    // Before the sweep, so a list that cannot be written deletes nothing.
    let list = list
        .map(|path| new_private_file(path).with_context(|| format!("creating {}", path.display())))
        .transpose()?;
    let pools = db::connect_domains(&config.database)
        .await
        .context("connecting to PostgreSQL")?;
    let sweep = Sweep::new(
        engine.store().clone(),
        &pools,
        config.record.multimedia.orphan_grace.get(),
    );
    let report = if apply {
        sweep.run().await
    } else {
        sweep.plan().await
    };
    pools.close().await;
    let report = report.context("sweeping the multimedia blob store")?;
    println!(
        "{} blob(s) in bucket `{}`: {} referenced, {} younger than the grace period, {} orphaned",
        report.listed,
        engine.store().bucket(),
        report.referenced,
        report.too_young,
        report.orphans.len()
    );
    if apply {
        println!("deleted {} orphaned blob(s)", report.deleted);
    } else {
        for key in &report.orphans {
            println!("  {key}");
        }
        if !report.orphans.is_empty() {
            println!("to delete them, run: ferroehr db sweep-blobs --apply");
        }
    }
    for line in remarks(&report, engine.store().bucket()) {
        println!("{line}");
    }
    let Some(mut list) = list else {
        return Ok(());
    };
    write_missing(&mut list, &report.missing).context("writing the list")?;
    if report.missing.is_empty() {
        return Ok(());
    }
    Err(MissingImages(report.missing.len()).into())
}

/// A file that did not exist, which only its owner reads.
#[cfg(feature = "multimedia")]
fn new_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// What a sweep of `bucket` says about the images versions name: counts, and no record,
/// since a scheduled run's output is a log.
#[cfg(feature = "multimedia")]
fn remarks(
    report: &ferroehr::extensions::multimedia::sweep::SweepReport,
    bucket: &str,
) -> Vec<String> {
    let mut said = vec![format!(
        "{} place(s) in stored versions name a blob that the bucket does not hold",
        report.missing.len()
    )];
    if !report.missing.is_empty() {
        said.push("to see which, run: ferroehr db sweep-blobs --list <FILE>".to_owned());
    }
    if report.elsewhere > 0 {
        said.push(format!(
            "{} blob(s) that versions name are in another bucket than `{bucket}`, and nobody \
             looked for them",
            report.elsewhere
        ));
    }
    said
}

/// Writes one line for each place in `missing` to `list`.
#[cfg(feature = "multimedia")]
fn write_missing(
    list: &mut impl std::io::Write,
    missing: &[ferroehr::extensions::multimedia::missing::MissingBlob],
) -> std::io::Result<()> {
    for gone in missing {
        let record = gone
            .ehr_id
            .map_or_else(|| "a party".to_owned(), |ehr_id| format!("EHR {ehr_id}"));
        writeln!(
            list,
            "{record}, version {}, {}: {}",
            gone.version_uid, gone.path, gone.key
        )?;
    }
    list.flush()
}

/// A build without the `multimedia` feature stores no blob to sweep.
///
/// # Errors
/// Always: the subcommand needs the `multimedia` feature.
#[cfg(not(feature = "multimedia"))]
#[expect(
    clippy::unused_async,
    reason = "signature parity with the multimedia twin, which awaits"
)]
async fn sweep_blobs(
    _config: &ferroehr::config::FerroEhrConfig,
    _apply: bool,
    _list: Option<&Path>,
) -> anyhow::Result<()> {
    anyhow::bail!(
        "this binary was built without the `multimedia` feature, so it stores no blob to sweep"
    )
}

#[cfg(all(test, feature = "multimedia"))]
mod tests {
    use ferroehr::extensions::multimedia::missing::MissingBlob;
    use ferroehr::extensions::multimedia::sweep::SweepReport;

    use super::{new_private_file, remarks, write_missing};

    /// A scheduled sweep's output is a log, so it counts and names no record; the
    /// list names it, in a file that did not exist.
    #[test]
    fn a_sweep_names_a_record_in_its_list_and_nowhere_else() {
        let gone = MissingBlob {
            ehr_id: Some(uuid::Uuid::now_v7()),
            version_uid: "8849182c-82ad-4088-a07f-48ead4180515::cdr.example.com::1".to_owned(),
            path: "/content[at0001]/value".to_owned(),
            key: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
                .parse()
                .expect("a key"),
        };
        let report = SweepReport {
            missing: vec![gone.clone()],
            elsewhere: 2,
            ..SweepReport::default()
        };
        let ehr = gone.ehr_id.map_or_default(|id| id.to_string());
        let said = remarks(&report, "media").join("\n");
        assert!(said.starts_with("1 place(s)"), "{said}");
        assert!(said.contains("2 blob(s) that versions name are in another bucket"));
        for hidden in [&ehr, &gone.version_uid, &gone.key.to_string()] {
            assert!(!said.contains(hidden.as_str()), "{said}");
        }

        let place = std::env::temp_dir().join(format!("sweep-list-{}", uuid::Uuid::now_v7()));
        let mut list = new_private_file(&place).expect("a new file");
        write_missing(&mut list, &report.missing).expect("the list");
        assert!(new_private_file(&place).is_err(), "no file is overwritten");
        let listed = std::fs::read_to_string(&place).expect("the list reads");
        std::fs::remove_file(&place).expect("the list goes");
        assert!(
            listed.contains(&ehr) && listed.contains(&gone.version_uid),
            "{listed}"
        );
    }
}
