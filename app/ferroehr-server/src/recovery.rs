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
use ferroehr::service::admin::recovery::journal::StoreCount;
use ferroehr::service::admin::recovery::record::Withdrawn;
use ferroehr::service::admin::recovery::{Plan, Range, Reason};
use ferroehr::service::operator::Act;
use ferroehr::system_log::access_context::with_roles;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};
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
        /// Write the acts of the journal with their ids to this new file, which you
        /// alone can read; `-` prints them. Without it the acts are counted: an id
        /// says whose record was erased or restricted.
        #[arg(long, value_name = "FILE", requires = "journal")]
        plan: Option<PathBuf>,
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
    /// Write the acts of the journal that are owed and not done to a new file, which
    /// you alone can read, off the database: also when the journal is damaged.
    Owed {
        /// The file; `-` prints them.
        #[arg(long, value_name = "FILE")]
        plan: PathBuf,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
    /// Say from when to when nothing says what was withdrawn, for a database that
    /// kept no journal yet or whose journal was lost, damaged or replaced by an older
    /// copy. With `--apply` you accept that by name, the audit trail keeps it, and the
    /// journal begins in the empty directory with what this database still names.
    /// Without `[recovery]` it ends the keeping of a journal: from then on nobody can
    /// tell that this database was restored.
    AcceptGap {
        /// Accept it, and begin or end the journal.
        #[arg(long)]
        apply: bool,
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
    /// You do it by hand before you let anybody in.
    ByHandNext,
}

impl From<Why> for Reason {
    fn from(why: Why) -> Self {
        match why {
            Why::DoneAgain => Self::DoneAgain,
            Why::ChangedSince => Self::ChangedSince,
            Why::NothingEnded => Self::NothingEnded,
            Why::NotOurs => Self::NotOurs,
            Why::ByHandNext => Self::ByHandNext,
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
    let (asked, apply, (accept_gap, listed), operator) = match cmd {
        RecoveryCmd::AcceptGap { apply, operator } => {
            return begin_journal(*apply, operator, file, sets).await;
        }
        RecoveryCmd::Owed { plan, operator } => return owed(plan, operator, file, sets).await,
        RecoveryCmd::Close {
            acts,
            reason,
            asked,
            operator,
        } if asked.journal => {
            let named: Vec<uuid::Uuid> = ids(&text(acts).await?)?;
            let closed =
                crate::operator::run_restored(operator, file, sets, async |session, config| {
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
            let closed =
                crate::operator::run_restored(operator, file, sets, async |session, config| {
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
            plan,
            operator,
        } => (asked, apply, (*accept_gap, plan.as_deref()), operator),
    };
    if asked.journal {
        let how = (apply.as_deref(), accept_gap, listed);
        return replay_journal(how, operator, file, sets).await;
    }
    let told = text(&asked.record).await?;
    let plan = crate::operator::run_restored(operator, file, sets, async |session, config| {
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

/// The reading of a journal's acts, which name whose record was erased, restricted
/// or kept from a use, as the audit trail keeps it: how many and no id.
fn reading(operation: &'static str, about: String) -> Act {
    Act {
        operation,
        action: EventActionCode::Read,
        object: ObjectClass::ApplicationActivity,
        object_id: Some(about),
    }
}

/// Writes `text`, which holds ids, to the new file `to` that its owner alone reads,
/// or prints it for `-`.
#[expect(
    clippy::print_stdout,
    reason = "the subcommand's PURPOSE is console output (.claude/rules/reliability.md §tools)"
)]
fn listed(to: &Path, text: &str) -> anyhow::Result<()> {
    use std::io::Write as _;
    if to == Path::new("-") {
        println!("{text}");
        return Ok(());
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(to)
        .and_then(|mut file| writeln!(file, "{text}"))
        .with_context(|| format!("writing {}", to.display()))
}

/// Prints how much the restored stores owe to their journals and, with the digest
/// of that plan, does it.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the subcommand's PURPOSE is console output (.claude/rules/reliability.md §tools)"
)]
async fn replay_journal(
    (apply, accept_gap, to): (Option<&str>, bool, Option<&Path>),
    operator: &Operator,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    #[derive(serde::Serialize)]
    struct Counted<'a> {
        stores: Vec<StoreCount<'a>>,
    }
    let (plan, starts) =
        crate::operator::run_restored(operator, file, sets, async |session, config| {
            let stores = journals(config, session).await?;
            let service = &session.service;
            let plan = match apply {
                None => {
                    let about = format!("journal:{}", if to.is_some() { "acts" } else { "counts" });
                    let planning = service.journal_plan(&stores);
                    session
                        .act(reading("admin_journal_plan", about), planning)
                        .await?
                }
                Some(digest) => {
                    // A grant is a policy party, which an administrator alone ends.
                    let roles = vec![config.authz.rbac.admin_role.clone()];
                    let by = session.identity();
                    let applying = service.apply_journal(by, &stores, digest, accept_gap);
                    with_roles(roles, Box::pin(applying)).await?
                }
            };
            if let Some(to) = to {
                listed(to, &named(plan.digest()?, &plan)?)?;
            }
            if to != Some(Path::new("-")) {
                let stores = plan.counted();
                println!("{}", named(plan.digest()?, &Counted { stores })?);
            }
            let mut starts = apply.is_some();
            for store in stores.iter().filter(|_| apply.is_some()) {
                starts &= matches!(
                    store.standing().await?,
                    Standing::Even | Standing::Held { .. }
                );
            }
            Ok((plan, starts))
        })
        .await?;
    if apply.is_none() {
        eprintln!("nothing is changed: read the plan, then run this again with --apply DIGEST");
        return Ok(());
    }
    let left = plan.left();
    anyhow::ensure!(
        left == 0 || !starts,
        "the server can start, and {left} erased records are held under a restriction until a person \
         decided on them, because a document in each is another person's or may be. The plan of \
         `--plan FILE` names them and what to do; until then the health of the server is DEGRADED"
    );
    anyhow::ensure!(
        left == 0,
        "the server does not serve yet: {left} acts are left. Write them to a file with `ferroehr \
         recovery owed --plan FILE --operator NAME`, do each by hand and close it with `ferroehr \
         recovery close --journal --acts FILE --reason REASON --operator NAME`, or run this again \
         without --apply for a new plan"
    );
    for store in &plan.stores {
        let until = store.journal_until.as_deref().unwrap_or("its beginning");
        eprintln!(
            "{}: everything the journal holds is in force. It ends at {until}: when the server ran \
             after that, the journal is an older copy and lacks what was withdrawn since",
            store.store
        );
    }
    eprintln!("the server can start");
    Ok(())
}

/// Writes the acts the stores owe to `to`, off the stores alone.
async fn owed(
    to: &Path,
    operator: &Operator,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    crate::operator::run_restored(operator, file, sets, async |session, config| {
        let mut lines = Vec::new();
        for store in journals(config, session).await? {
            for (id, object) in store.owing().await? {
                lines.push(format!("{id}\t{}\t{object}", store.name()));
            }
        }
        let about = format!("journal:{}", lines.len());
        let read = async { Ok::<_, ferroehr::error::ServiceError>(()) };
        session
            .act(reading("admin_journal_owed", about), read)
            .await?;
        listed(to, &lines.join("\n"))
    })
    .await
}

/// Says what no journal can say of each store and, to `apply`, begins its journal.
#[expect(
    clippy::print_stderr,
    reason = "the subcommand's PURPOSE is console output (.claude/rules/reliability.md §tools)"
)]
async fn begin_journal(
    apply: bool,
    operator: &Operator,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    crate::operator::run_restored(operator, file, sets, async |session, config| {
        let Some(stores) = crate::withdrawals::stores(config, session.pools()).await? else {
            return end_journal(apply, session).await;
        };
        for store in stores {
            store.begin().await?;
            let standing = store.standing().await?;
            if standing == Standing::Even {
                eprintln!("{}: the journal is whole and stays", store.name());
                continue;
            }
            let from = Store::silent_from(standing).map_err(|_e| {
                anyhow::anyhow!("no gap is accepted here: {}", store.told(standing))
            })?;
            let from = from.map_or_else(|| "its beginning".to_owned(), |from| from.to_string());
            eprintln!(
                "{}: nothing says what was withdrawn from {from} until now. When this database was \
                 restored, what was withdrawn after its backup is not in force: ask the audit \
                 repository before you start the server",
                store.name()
            );
            if apply {
                let beginning = session
                    .service
                    .begin_journal_anew(session.identity(), &store);
                let lines = beginning.await?;
                eprintln!(
                    "{}: accepted; the journal begins with {lines} lines",
                    store.name()
                );
            } else {
                eprintln!("nothing is changed: run this again with --apply to accept that");
            }
        }
        Ok(())
    })
    .await
}

/// Says what it means to keep no journal any more and, to `apply`, ends it.
#[expect(
    clippy::print_stderr,
    reason = "the subcommand's PURPOSE is console output (.claude/rules/reliability.md §tools)"
)]
async fn end_journal(apply: bool, session: &Session) -> anyhow::Result<()> {
    let pools = session.pools();
    let mut kept = false;
    for pool in [&pools.clinical, &pools.party] {
        kept |= ferroehr::withdrawals::restore::keeps(pool).await?.is_some();
    }
    if !kept {
        eprintln!("this database keeps no journal of withdrawals, and [recovery] names none");
        return Ok(());
    }
    eprintln!(
        "[recovery] is not set and this database keeps a journal of withdrawals. When the database \
         was restored, put [recovery] back and run `ferroehr recovery replay --journal`: what was \
         withdrawn after its backup is not in force. Otherwise the journal can end here: after the \
         next restore nobody is told what was withdrawn since the backup"
    );
    if apply {
        session.service.end_journal(session.identity()).await?;
        eprintln!("accepted; no journal is kept any more, and the server can start");
    } else {
        eprintln!("nothing is changed: run this again with --apply to accept that");
    }
    Ok(())
}
