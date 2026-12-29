// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whoever runs the server, acting with a subcommand on the record it holds.
//!
//! Such a subcommand runs the service the server runs, on the server's own
//! configuration and database roles, and leaves the record a request would,
//! naming the operator and the operating-system account. What names a person
//! is read from a file or standard input, never from the command line, which
//! every account of the machine can read. No openEHR spec governs the
//! operation of a server: our own design.

use std::path::Path;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::Arc;

use anyhow::Context as _;
use ferroehr::config::FerroEhrConfig;
use ferroehr::db::domain::DomainPools;
use ferroehr::error::ServiceError;
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr_index::provider::EhrIndexProvider;
use ferroehr::service::operator::Act;
use ferroehr::versioning::committer::CommitterIdentity;
use ferroehr::versioning::signature::signer::Signer;

/// The commands with which whoever runs the server acts on the record.
#[derive(Debug, clap::Subcommand)]
pub enum OperatorCmd {
    /// Write every EHR and party to an archive on this machine, then exit.
    Dump(crate::dump_load::DumpArgs),
    /// Store the EHRs and parties of an archive `dump` wrote, then exit.
    Load(crate::dump_load::LoadArgs),
    /// Archival storage: move EHRs and parties there and back.
    Archive {
        /// Which step to run.
        #[command(subcommand)]
        cmd: crate::archive::ArchiveCmd,
    },
    /// The two stored copies of each version: compare them, or derive the
    /// rows AQL reads again.
    Integrity {
        /// Which step to run.
        #[command(subcommand)]
        cmd: crate::integrity::IntegrityCmd,
    },
    /// The delivery of the audit records to the configured sinks.
    AuditDelivery {
        /// Which step to run.
        #[command(subcommand)]
        cmd: crate::audit_delivery::AuditDeliveryCmd,
    },
    /// The access settings of an EHR: repair ones that do not parse.
    EhrAccess {
        /// Which step to run.
        #[command(subcommand)]
        cmd: crate::ehr_access::EhrAccessCmd,
    },
    /// The demographic parties: physically delete one.
    Party {
        /// Which step to run.
        #[command(subcommand)]
        cmd: crate::party::PartyCmd,
    },
    /// After a restore, do again what was withdrawn between the backup and the
    /// loss.
    Recovery {
        /// Which step to run.
        #[command(subcommand)]
        cmd: crate::recovery::RecoveryCmd,
    },
}

impl OperatorCmd {
    /// Runs the command.
    ///
    /// # Errors
    /// Those of the command.
    pub(crate) async fn run(
        &self,
        file: Option<&Path>,
        sets: &[(String, String)],
    ) -> anyhow::Result<()> {
        match self {
            Self::Dump(args) => Box::pin(crate::dump_load::dump(args, file, sets)).await,
            Self::Load(args) => Box::pin(crate::dump_load::load(args, file, sets)).await,
            Self::Archive { cmd } => Box::pin(crate::archive::run(cmd, file, sets)).await,
            Self::Integrity { cmd } => Box::pin(crate::integrity::run(cmd, file, sets)).await,
            Self::AuditDelivery { cmd } => {
                Box::pin(crate::audit_delivery::run(cmd, file, sets)).await
            }
            Self::EhrAccess { cmd } => Box::pin(crate::ehr_access::run(cmd, file, sets)).await,
            Self::Party { cmd } => Box::pin(crate::party::run(cmd, file, sets)).await,
            Self::Recovery { cmd } => Box::pin(crate::recovery::run(cmd, file, sets)).await,
        }
    }
}

/// Who runs the act.
#[derive(Debug, Clone, clap::Args)]
pub struct Operator {
    /// The operator the audit record names, beside the operating-system
    /// account that ran the command.
    #[arg(long, value_name = "NAME")]
    pub operator: String,
}

/// The service an act runs on, and who runs it.
#[derive(Debug)]
pub(crate) struct Session {
    /// The service the server runs.
    pub(crate) service: FerroEhrService,
    identity: CommitterIdentity,
    pools: DomainPools,
}

impl Session {
    /// Who runs the acts.
    pub(crate) fn identity(&self) -> &CommitterIdentity {
        &self.identity
    }

    /// The pools the service runs on.
    pub(crate) fn pools(&self) -> &DomainPools {
        &self.pools
    }

    /// Runs `work` as the operator and records it as `act`.
    ///
    /// # Errors
    /// As [`FerroEhrService::operate`].
    pub(crate) async fn act<T>(
        &self,
        act: Act,
        work: impl Future<Output = Result<T, ServiceError>>,
    ) -> Result<T, ServiceError> {
        self.service.operate(self.identity.clone(), act, work).await
    }
}

/// Runs `work` on the configured service as `operator` ([`run_restored`]), on a
/// database that was not restored since its journal of withdrawals was written, and
/// copies to that journal what `work` withdrew.
///
/// # Errors
/// Those of [`run_restored`], and a store that does not stand even with its journal.
pub(crate) fn run<'a, T: 'a>(
    operator: &'a Operator,
    file: Option<&'a Path>,
    sets: &'a [(String, String)],
    work: impl AsyncFnOnce(&Session, &FerroEhrConfig) -> anyhow::Result<T> + 'a,
) -> Pin<Box<dyn Future<Output = anyhow::Result<T>> + 'a>> {
    run_restored(operator, file, sets, async move |session, config| {
        let stores = crate::withdrawals::even(config, session.pools()).await?;
        let done = work(session, config).await;
        if let Some(stores) = &stores {
            crate::withdrawals::copied(stores).await;
        }
        done
    })
}

/// Opens the configured service, runs `work` on it as `operator`, and hands
/// the audit trail what is still to be written before it returns. The database may
/// be a restored one: for the commands that put it right.
///
/// # Errors
/// An empty operator, a configuration that does not load or validate, a
/// database, key or audit trail that cannot be opened, or the failure of
/// `work`.
pub(crate) fn run_restored<'a, T: 'a>(
    operator: &'a Operator,
    file: Option<&'a Path>,
    sets: &'a [(String, String)],
    work: impl AsyncFnOnce(&Session, &FerroEhrConfig) -> anyhow::Result<T> + 'a,
) -> Pin<Box<dyn Future<Output = anyhow::Result<T>> + 'a>> {
    Box::pin(async move {
        let config = ferroehr::config::load(file, sets)?;
        config.validate()?;
        let name = operator.operator.trim();
        anyhow::ensure!(!name.is_empty(), "--operator names the operator");
        let identity = committer(name, &os_account()?, config.api.basic_issuer());
        let signer = Arc::new(
            Signer::from_config(&config.record.signing).context("initialising the keyring")?,
        );
        let ehr_index =
            EhrIndexProvider::from_config(config.record.subject_index, config.pixm.as_ref())
                .context("building the [pixm] identity source")?;
        crate::config_check::refuse_declared(&config)?;
        let pools = crate::pools::connect(&config, crate::pools::Opening::OneShot).await?;
        let deployment = crate::evaluate_deployment(&config, &pools).await?;
        let access_log =
            crate::access_log::build(&config, pools.audit.clone(), Arc::clone(&signer))?;
        let (sender, handle) =
            crate::start_audit(&config.audit_section(), &pools.clinical, &pools.audit).await?;
        if let Some(sender) = &sender {
            let installed = sender.store().use_access_log(access_log.store().clone());
            tracing::debug!(
                installed,
                "the entries are appended through the configured store"
            );
        }
        let done = async {
            let service =
                crate::assemble_service(&config, &pools, sender, signer, deployment, ehr_index)?;
            service
                .prepare_fences()
                .await
                .context("reading the access fence key")?;
            crate::policy::read(&service).await?;
            Box::pin(work(
                &Session {
                    service,
                    identity,
                    pools: pools.clone(),
                },
                &config,
            ))
            .await
        }
        .await;
        if let Some(handle) = handle {
            handle.shutdown(crate::AUDIT_STOP_TIMEOUT).await;
        }
        pools.close().await;
        done
    })
}

/// The text of `source`, a file or, for `-`, standard input.
///
/// # Errors
/// It does not read as UTF-8 text.
pub(crate) async fn text(source: &Path) -> anyhow::Result<String> {
    if source != Path::new("-") {
        return tokio::fs::read_to_string(source)
            .await
            .with_context(|| format!("reading {}", source.display()));
    }
    tokio::task::spawn_blocking(|| std::io::read_to_string(std::io::stdin()))
        .await
        .context("reading standard input")?
        .context("reading standard input")
}

/// The JSON document `text` holds; `what` says what it is.
///
/// It can name a person, so a refusal says where the text stops reading and
/// quotes none of it.
///
/// # Errors
/// `text` does not read as one.
pub(crate) fn document<T: serde::de::DeserializeOwned>(
    text: &str,
    what: &str,
) -> anyhow::Result<T> {
    serde_json::from_str(text).map_err(|refused| {
        anyhow::anyhow!(
            "the input does not read at line {} column {}: it is {what}",
            refused.line(),
            refused.column()
        )
    })
}

/// The ids in `text`, one a line, blank lines left out.
///
/// # Errors
/// A line that is no id, named by its number, and a text that holds none.
pub fn ids<T: FromStr>(text: &str) -> anyhow::Result<Vec<T>> {
    let mut ids = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(id) = line.parse() else {
            anyhow::bail!("line {} is no id: nothing is done", index + 1);
        };
        ids.push(id);
    }
    anyhow::ensure!(!ids.is_empty(), "no id is given: nothing is done");
    Ok(ids)
}

/// The committer an operator's act runs as.
#[must_use]
pub fn committer(operator: &str, account: &str, local_issuer: &str) -> CommitterIdentity {
    CommitterIdentity {
        subject: operator.trim().to_owned(),
        id_type: "operator",
        issuer: None,
        local_issuer: local_issuer.into(),
        client: Some(account.to_owned()),
        person: false,
        party: None,
        representative: false,
        bound: None,
        system: false,
        agent: None,
        external: None,
    }
}

/// The operating-system account this process runs as: its effective user's
/// name and id, as `os:<name>/<uid>`, or `os:<uid>` when the user database
/// names none.
///
/// # Errors
/// When the user database cannot be read.
#[cfg(unix)]
pub fn os_account() -> anyhow::Result<String> {
    let uid = nix::unistd::geteuid();
    let user = nix::unistd::User::from_uid(uid).context("reading the effective user")?;
    Ok(match user {
        Some(user) => format!("os:{}/{uid}", user.name),
        None => format!("os:{uid}"),
    })
}

/// The operating-system account this process runs as; a platform without
/// Unix user ids names none, so an operator's act is refused there.
///
/// # Errors
/// Always.
#[cfg(not(unix))]
pub fn os_account() -> anyhow::Result<String> {
    anyhow::bail!("an operator's act records the effective user, which this platform does not name")
}

#[cfg(test)]
mod tests {
    use ferroehr::ids::EhrId;

    use super::ids;

    #[test]
    fn a_list_reads_one_id_a_line() {
        let text =
            "7d44b88c-4199-4bad-97dc-d78268e01398\n\n 297c3e91-7c17-4497-85dd-01e05aaae44e \n";
        let read: Vec<EhrId> = ids(text).expect("two ids");
        assert_eq!(read.len(), 2);
    }

    /// One line that is no id refuses the whole list, by its number: the line
    /// itself may be a name typed by mistake.
    #[test]
    fn a_line_that_is_no_id_refuses_the_list_without_quoting_it() {
        let text = "7d44b88c-4199-4bad-97dc-d78268e01398\nJane Doe\n";
        let refused = ids::<EhrId>(text).expect_err("refused").to_string();
        assert!(refused.contains("line 2"), "{refused}");
        assert!(!refused.contains("Jane"), "{refused}");
    }

    /// An empty list names nobody, so it never reaches an act.
    #[test]
    fn a_list_without_an_id_is_refused() {
        assert!(ids::<EhrId>("\n \n").is_err());
    }
}
