// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shared party mapping on the server.
//!
//! A change to those is a stop-the-world step: every replica stops, the
//! refill runs, and replicas with the new mapping start. A key issuer added
//! or removed is no such change: each is a key space the replicas add,
//! fill and retire while they serve
//! ([`ferroehr::party_binding::key_space`]). No openEHR spec governs the
//! binding: our own design.

use ferroehr::service::ehr::access_projection::Rebuild;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use clap::Subcommand;
use ferroehr::config::FerroEhrConfig;
use ferroehr::db::domain::DomainPools;
use ferroehr::ids::VoId;
use ferroehr::party_binding::check::{Administrator, BasicUser, CheckInput, Expected, Report};
use ferroehr::party_binding::fill::{LEASE_RENEWAL, LEASE_TTL, Lease};
use ferroehr::party_binding::grants::bootstrap::{ClientGrant, GrantElement, Granted, PersonGrant};
use ferroehr::party_binding::grants::operation::{Operation, PROVIDER};
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::adopt::{AdoptInput, AdoptReport};
use ferroehr::service::message::import_policy::ImportPolicy;

use crate::operator::Operator;

mod rekey;

/// `ferroehr party-binding …` subcommands.
#[derive(Debug, Subcommand)]
pub enum PartyBindingCmd {
    /// Rebuild the binding side table, the policy grants included, from the
    /// party versions under the configured mapping and store its digest. Run
    /// it with every replica stopped: it refuses while a replica's lease is
    /// live. A key issuer added or removed needs no refill: the running
    /// replicas fill and retire its key space themselves. With no mapping
    /// configured it rebuilds the policy grants alone.
    /// It then rebuilds the `EHR_ACCESS` projection from every EHR's current
    /// `EHR_ACCESS` version.
    Refill,
    /// Report, from the party versions and writing nothing, what binding
    /// will make of them: the keys per issuer, duplicates, inactive and
    /// abandoned persons, the provisional persons just-in-time creation
    /// left incomplete for longer than `[authz.party_binding]
    /// provisional_report_after`, those whose issuer has no grant that
    /// names its professionals, key-bearing persons with no
    /// professional `ROLE`, the mapped Basic users, and the committer that
    /// introduced each key. It exits non-zero on a duplicate, a missing
    /// person or a key whose committer fails the provenance rule.
    Check(CheckArgs),
    /// Give each listed `PERSON` a professional `ROLE` of the mapping's role
    /// template, in one demographic CONTRIBUTION committed by the first
    /// administrator named, with one access record per adopted `PERSON`. It
    /// refuses, naming them, the `PERSON`s whose key fails the provenance
    /// rule of `check`.
    Adopt(AdoptArgs),
    /// Grant an operation of the `openehr_access` terminology to a
    /// client, on the operator's authority: an `AGENT` carrying the client
    /// identifier, unless an `ACTOR` names the client already, and a `ROLE`
    /// it performs whose capability grants the operation with the scope
    /// elements given. It is the first grant of a new deployment, such as the
    /// `scim_provision` of the client that provisions the administrators;
    /// every later grant is an administrator's write through the
    /// Demographic API. A client that holds the operation already gets
    /// nothing. With `--basic-user`, the `ROLE` is performed by the `PERSON`
    /// the Basic user binds to, such as the `hold_scopes` of a development
    /// lane's users.
    Grant(GrantArgs),
    /// Give a `PERSON` another binding key, so another login is taken for it.
    /// The old key stops binding in the same commit, and one access record names
    /// the `PERSON` and the issuer, never a key. Refused when the new key is
    /// bound already.
    Rekey {
        /// The file with the change, as JSON: `party_id`, the `PERSON`'s
        /// container id, and the new key's `issuer` and `id`; `-` reads
        /// standard input.
        #[arg(long, value_name = "FILE", default_value = "-")]
        input: PathBuf,
        /// Who runs it.
        #[command(flatten)]
        operator: Operator,
    },
}

/// The operator input of `ferroehr party-binding grant`.
#[derive(Debug, Clone, clap::Args)]
pub struct GrantArgs {
    /// The issuer of the client's tokens.
    #[arg(
        long,
        value_name = "ISSUER",
        required_unless_present = "basic_user",
        requires = "client_id"
    )]
    pub issuer: Option<String>,
    /// The client's OAuth 2.0 `client_id`.
    #[arg(
        long,
        value_name = "CLIENT_ID",
        required_unless_present = "basic_user",
        requires = "issuer"
    )]
    pub client_id: Option<String>,
    /// The Basic user of `[[auth.basic.users]]` whose `PERSON` is granted
    /// the operation, found by the binding key
    /// `[[authz.party_binding.basic_user]]` maps it by, in place of a client.
    #[arg(long, value_name = "USER", conflicts_with_all = ["issuer", "client_id"])]
    pub basic_user: Option<String>,
    /// The operation's code, such as `scim_provision`.
    #[arg(long, value_name = "CODE")]
    pub operation: String,
    /// A scope element of the grant, its code of the draft access terminology
    /// and the text it names, such as `binding_issuer=urn:example:login`.
    #[arg(long = "element", value_name = "CODE=TEXT")]
    pub elements: Vec<String>,
    /// The issuer of a `provider` element's `DV_IDENTIFIER`, paired in order
    /// with `--provider-id`: a provider whose care relationships and
    /// memberships a `write_care_relationship` grant writes.
    #[arg(
        long = "provider-issuer",
        value_name = "ISSUER",
        requires = "provider_ids"
    )]
    pub provider_issuers: Vec<String>,
    /// The id of a `provider` element's `DV_IDENTIFIER`, paired in order with
    /// `--provider-issuer`.
    #[arg(long = "provider-id", value_name = "ID", requires = "provider_issuers")]
    pub provider_ids: Vec<String>,
}

/// Who the provenance rule accepts as the committer that introduced a key.
#[derive(Debug, Clone, clap::Args)]
pub struct ProvenanceArgs {
    /// An administrator, named by the container id of its `PERSON`: a key
    /// its commit introduced passes the provenance rule.
    #[arg(long = "admin", value_name = "PARTY_ID")]
    pub admins: Vec<uuid::Uuid>,
    /// An administrator, named by the `identifier_issuer` and value of a
    /// binding key its `PERSON` carries.
    #[arg(long = "admin-key", num_args = 2, value_names = ["ISSUER", "KEY"])]
    pub admin_keys: Vec<String>,
    /// The committer name of a migration the operator declares: a key its
    /// commit introduced passes the provenance rule.
    #[arg(long = "migration", value_name = "COMMITTER_NAME")]
    pub migrations: Vec<String>,
}

/// The operator input of `ferroehr party-binding adopt`.
#[derive(Debug, Clone, clap::Args)]
pub struct AdoptArgs {
    /// The administrators and migrations; the first administrator named
    /// commits the adoption.
    #[command(flatten)]
    pub provenance: ProvenanceArgs,
    /// The container ids of the `PERSON`s to adopt.
    #[arg(value_name = "PARTY_ID", required = true)]
    pub parties: Vec<uuid::Uuid>,
}

/// The operator input of `ferroehr party-binding check`.
#[derive(Debug, Clone, clap::Args)]
pub struct CheckArgs {
    /// The administrators and migrations the provenance rule accepts.
    #[command(flatten)]
    pub provenance: ProvenanceArgs,
    /// The identity provider's assigned users, one login identifier per
    /// line: every one with no `PERSON` is listed.
    #[arg(long, value_name = "FILE")]
    pub expected: Option<PathBuf>,
    /// The `identifier_issuer` the `--expected` logins are keys of; needed
    /// when more than one `[auth.issuer.<name>.party]` table is configured.
    #[arg(long, value_name = "ISSUER", requires = "expected")]
    pub expected_issuer: Option<String>,
}

/// Returns `service` with the import rules, the grant ceiling
/// (`[authz.grants] allowed`), the trust the federation agreements are
/// judged against and the configured party mapping installed.
///
/// # Errors
/// A selector path that does not compile, which the configuration check
/// reports first.
pub fn install(
    service: FerroEhrService,
    config: &FerroEhrConfig,
) -> anyhow::Result<FerroEhrService> {
    let resolved = config
        .resolve_auth()
        .context("resolving [auth] for the party mapping")?;
    let key_issuers = ferroehr::config::binding::key_issuers(&resolved);
    let logins = resolved
        .issuers
        .iter()
        .map(|settings| settings.issuer.clone())
        .chain(key_issuers.iter().cloned());
    let holder = service.access_policy().log_retention().period;
    let service = service
        .with_import_policy(ImportPolicy::new(logins))
        .with_grant_ceiling(config.authz.grants.ceiling(&config.authz.rbac))
        .with_party_namespace(&config.authz.party_binding.namespace)
        .with_federation_trust(ferroehr::config::federation::trust(
            &config.auth.shared,
            &config.audience_bases(),
            holder,
        ));
    let sections = config.authz.party_binding.sections();
    Ok(service
        .with_mapped_party_templates(sections.mapped_templates())
        .with_binding_mapping(mapping(config)?))
}

/// The configured party mapping.
///
/// # Errors
/// As [`install`].
pub(crate) fn mapping(
    config: &FerroEhrConfig,
) -> anyhow::Result<ferroehr::party_binding::BindingMapping> {
    let resolved = config
        .resolve_auth()
        .context("resolving [auth] for the party mapping")?;
    ferroehr::config::binding::installed_mapping(
        &config.authz.party_binding.sections(),
        &resolved,
        &config.authz.rbac.admin_role,
    )
    .context("compiling [authz.party_binding]")
}

/// Prepares this replica's party store before it takes traffic.
///
/// # Errors
/// A default definition the definition store refuses, two `AGENT`s naming
/// one client, a template the mapping cannot use, a table filled under
/// another mapping, a value two parties carry, or a party store failure.
pub async fn prepare(
    service: &Arc<FerroEhrService>,
    config: &FerroEhrConfig,
) -> anyhow::Result<Option<Held>> {
    service
        .seed_default_definitions()
        .await
        .context("seeding the default definitions")?;
    service
        .point_records_at_latest()
        .await
        .context("bringing the compositions, statuses and folders to their latest version")?;
    service
        .fill_head_archetypes()
        .await
        .context("filling the root archetype of the head rows that name none")?;
    service
        .fill_stated_templates()
        .await
        .context("filling the template of the compositions whose rows name none")?;
    service
        .rebuild_ehr_access_projection(Rebuild::Fill)
        .await
        .context("filling the EHR_ACCESS projection")?;
    service
        .read_grants()
        .await
        .context("reading the policy grants")?;
    service.grants().log_agreements();
    service.grants().log_unlisted_relays();
    service.grants().log_unnamed_admissions();
    service
        .grants()
        .spawn_refresher(std::time::Duration::from_secs(60));
    service.spawn_care_projector();
    let errors = service
        .party_mapping_errors(&config.authz.party_binding.sections())
        .await?;
    anyhow::ensure!(
        errors.is_empty(),
        "[authz.party_binding] is refused: {}",
        errors.join("; ")
    );
    let moved = service
        .copying_fences(service.point_heads_at_latest())
        .await
        .context("bringing the parties to their latest version")?;
    if moved > 0 {
        service
            .read_grants()
            .await
            .context("reading the policy grants of the parties that moved")?;
    }
    service
        .copying_fences(service.store_memberships_apart())
        .await
        .context("storing the memberships party versions hold as relationships of their own")?;
    let lease = service
        .take_binding_lease(uuid::Uuid::now_v7())
        .await
        .context("preparing the party binding side table")?;
    service
        .look_for_missing_numbers()
        .await
        .context("looking whether the patients are found by their number")?;
    let Some(lease) = lease else {
        return Ok(None);
    };
    service
        .mark_undone_merges()
        .await
        .context("marking the records of the undone merges that wait for a decision")?;
    service
        .settle_records_in_doubt()
        .await
        .context("telling the clinical store which records are in doubt")?;
    let lease = Arc::new(lease);
    let renewing = Arc::clone(&lease);
    let tending = Arc::clone(service);
    let renewal = tokio::spawn(async move {
        let mut tick = tokio::time::interval(LEASE_RENEWAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            // NOTE: our own design (#7002), a key space the lease tends raises fences, copied here.
            if let Err(e) = tending.copying_fences(renewing.tend()).await {
                tracing::warn!(
                    error = %ferroehr::error::ErrorChain::new(&e),
                    "the party binding lease could not be renewed or its key spaces tended"
                );
            }
        }
    });
    Ok(Some(Held { lease, renewal }))
}

/// This replica's lease, renewed in the background.
#[derive(Debug)]
pub struct Held {
    /// The lease.
    lease: Arc<Lease>,
    /// The renewal task.
    renewal: tokio::task::JoinHandle<()>,
}

impl Held {
    /// Stops renewing and releases the lease, so a refill need not wait for
    /// it to lapse.
    pub async fn release(self) {
        let Self { lease, renewal } = self;
        renewal.abort();
        // NOTE: tokio JoinHandle::abort, the aborted task drops its clone of the
        // lease, so this one is the last; the join error of the abort is expected.
        let lease = match renewal.await {
            Ok(()) | Err(_) => Arc::try_unwrap(lease),
        };
        if let Ok(lease) = lease
            && let Err(e) = lease.release().await
        {
            tracing::warn!(
                error = %ferroehr::error::ErrorChain::new(&e),
                "the party binding lease could not be released; it lapses unrenewed"
            );
        }
    }
}

/// What an operator has to know of the patients a refill closed (#8881); `None` when every
/// number finds its patient. `asked` says whether a patient index is configured.
///
/// # Errors
/// When the party store does not answer.
async fn closed_by_refill(
    service: &FerroEhrService,
    asked: bool,
) -> anyhow::Result<Option<String>> {
    let (closed, _) = service
        .pmir_closed_count()
        .await
        .context("counting the patients no number finds yet")?;
    Ok((closed > 0).then(|| told_of_closed(closed, asked)))
}

/// The text about `closed` patients no number finds yet.
fn told_of_closed(closed: i64, asked: bool) -> String {
    let opens = if asked {
        "Nothing is to be done: a running server asks the patient index about each and opens them \
         by itself. RATE_HERE \
         `ferroehr pmir list` shows how many are left and who stays closed"
    } else {
        "No [pix] is configured, so nobody asks the patient index about them: configure it, or \
         open each with `ferroehr pmir open-numbers`"
    };
    format!(
        "{closed} patients are not found by their number yet, since the patient index may have \
         taken one away while they were not stored. {opens}. Until then their EHR id, their \
         pseudonym and a care relationship find the record. A contact point that asks by the \
         number gets a 503, and who has the number alone, in an emergency too, finds no record"
    )
}

/// `ferroehr party-binding refill`.
///
/// # Errors
/// The configuration does not load or validate, a replica's lease is live, a
/// value two parties carry, two `AGENT`s naming one client, or the party
/// store fails.
#[expect(
    clippy::print_stdout,
    reason = "the party-binding subcommand's PURPOSE is console output \
              (.claude/rules/reliability.md §tools)"
)]
pub async fn run(
    cmd: &PartyBindingCmd,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    match cmd {
        PartyBindingCmd::Refill => {
            let config = ferroehr::config::load(file, sets)?;
            config.validate()?;
            let pools = crate::pools::connect(&config, crate::pools::Opening::OneShot).await?;
            let journals = crate::withdrawals::even(&config, &pools).await?;
            let service = judged(&pools, &config).await?;
            service
                .copying_fences(service.point_heads_at_latest())
                .await
                .context("bringing the parties to their latest version")?;
            service
                .refill_binding(LEASE_TTL)
                .await
                .context("refilling the party binding side table")?;
            service
                .rebuild_ehr_access_projection(Rebuild::Refill)
                .await
                .context("refilling the EHR_ACCESS projection")?;
            crate::withdrawals::copied(journals.as_ref()).await;
            println!(
                "the party binding side table, the policy grants and the EHR_ACCESS projection \
                 are refilled under the configured mapping"
            );
            if let Some(closed) = closed_by_refill(&service, config.pix.is_some()).await? {
                println!("{closed}");
            }
            Ok(())
        }
        PartyBindingCmd::Check(args) => {
            let config = ferroehr::config::load(file, sets)?;
            config.validate()?;
            let report = check(args, &config).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            let failures = report.failures();
            anyhow::ensure!(
                failures.is_empty(),
                "the party binding pre-flight fails: {}",
                failures.join("; ")
            );
            Ok(())
        }
        PartyBindingCmd::Adopt(args) => {
            let config = ferroehr::config::load(file, sets)?;
            config.validate()?;
            let report = Box::pin(adopt(args, &config)).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        PartyBindingCmd::Grant(args) => {
            let config = ferroehr::config::load(file, sets)?;
            config.validate()?;
            let granted = Box::pin(grant(args, &config)).await?;
            println!("{}", serde_json::to_string_pretty(&granted)?);
            Ok(())
        }
        PartyBindingCmd::Rekey { input, operator } => {
            rekey::run(&crate::operator::text(input).await?, operator, file, sets).await
        }
    }
}

/// Runs `ferroehr party-binding check` over the configured database, with
/// no migration and no write.
///
/// # Errors
/// No mapping is configured, the mapping or the operator input is refused,
/// the `--expected` file does not read, or the party store fails.
pub async fn check(args: &CheckArgs, config: &FerroEhrConfig) -> anyhow::Result<Report> {
    let mut input = provenance_input(&args.provenance, config)?;
    if let Some(path) = &args.expected {
        let text = tokio::fs::read_to_string(path)
            .await
            .with_context(|| format!("reading the expected logins {}", path.display()))?;
        let issuers: Vec<&String> = input.key_types.keys().collect();
        let issuer = match (&args.expected_issuer, issuers.as_slice()) {
            (Some(issuer), _) => issuer.clone(),
            (None, [only]) => (*only).clone(),
            (None, _) => anyhow::bail!(
                "--expected-issuer names the issuer of the expected logins, one of {issuers:?}"
            ),
        };
        input.expected = Some(Expected {
            issuer,
            logins: text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
        });
    }
    let pools = ferroehr::db::connect_domains(&config.database)
        .await
        .context("connecting to PostgreSQL")?;
    input.scim_clients = scim_clients(&pools).await?;
    judged(&pools, config)
        .await?
        .check_binding(&input)
        .await
        .context("running the party binding pre-flight")
}

/// Runs `ferroehr party-binding adopt` over the configured database, with
/// the configured audit trail recording each adoption.
///
/// # Errors
/// No mapping is configured, the mapping or the operator input is refused,
/// an adoption is refused, or the party store fails.
pub async fn adopt(args: &AdoptArgs, config: &FerroEhrConfig) -> anyhow::Result<AdoptReport> {
    let mut input = AdoptInput {
        check: provenance_input(&args.provenance, config)?,
        parties: args.parties.iter().map(|party| VoId(*party)).collect(),
        namespace: config.authz.party_binding.namespace.clone(),
    };
    let pools = crate::pools::connect(config, crate::pools::Opening::OneShot).await?;
    let journals = crate::withdrawals::even(config, &pools).await?;
    input.check.scim_clients = scim_clients(&pools).await?;
    let (service, handle) = audited(&pools, config).await?;
    let adopted = service
        .adopt_persons(&input)
        .await
        .context("adopting the PERSONs");
    crate::withdrawals::copied(journals.as_ref()).await;
    drop(service);
    if let Some(handle) = handle {
        handle.shutdown(crate::AUDIT_STOP_TIMEOUT).await;
    }
    adopted
}

/// Runs `ferroehr party-binding grant` over the configured database, with
/// the configured audit trail recording the commits.
///
/// It runs on a restored store too, and without `[recovery]`: the one-shots of the Compose
/// files grant at every start and know no journal. The commit leaves its note, which the
/// server copies, and a replay leaves an act that was done since the restore to a person.
///
/// # Errors
/// An unknown operation code or a malformed element, the configuration's
/// mapping refused, a commit refused (an operation above `[authz.grants]
/// allowed` included), or the party store fails.
pub async fn grant(args: &GrantArgs, config: &FerroEhrConfig) -> anyhow::Result<Granted> {
    let operation = Operation::of(&args.operation).with_context(|| {
        format!(
            "{:?} is no operation of the openehr_access terminology",
            args.operation
        )
    })?;
    let elements = elements(args)?;
    let pools = crate::pools::connect(config, crate::pools::Opening::OneShot).await?;
    let (service, handle) = audited(&pools, config).await?;
    let granted = match (&args.basic_user, &args.issuer, &args.client_id) {
        (Some(user), _, _) => match basic_user_person(user, config, &pools).await {
            Ok(person) => service
                .grant_person(&PersonGrant {
                    person,
                    operation,
                    elements,
                })
                .await
                .with_context(|| format!("granting the operation to the PERSON of {user:?}")),
            Err(error) => Err(error),
        },
        (None, Some(issuer), Some(client_id)) => service
            .grant_client(&ClientGrant {
                issuer: issuer.clone(),
                client_id: client_id.clone(),
                operation,
                elements,
            })
            .await
            .context("granting the operation to the client"),
        _ => Err(anyhow::anyhow!(
            "name a client with --issuer and --client-id, or a Basic user with --basic-user"
        )),
    };
    drop(service);
    if let Some(handle) = handle {
        handle.shutdown(crate::AUDIT_STOP_TIMEOUT).await;
    }
    granted
}

/// The scope elements `args` give: each `--element` as a text, and each
/// `--provider-issuer` with the `--provider-id` in the same position as a
/// `provider` identifier.
///
/// # Errors
/// An element that is not `CODE=TEXT`, and provider flags that do not pair.
fn elements(args: &GrantArgs) -> anyhow::Result<Vec<GrantElement>> {
    let mut elements = args
        .elements
        .iter()
        .map(|element| {
            element
                .split_once('=')
                .map(|(code, text)| GrantElement::Text {
                    code: code.trim().to_owned(),
                    text: text.trim().to_owned(),
                })
                .with_context(|| format!("--element {element:?} is not CODE=TEXT"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    anyhow::ensure!(
        args.provider_issuers.len() == args.provider_ids.len(),
        "give each --provider-issuer with one --provider-id: {} issuers and {} ids",
        args.provider_issuers.len(),
        args.provider_ids.len()
    );
    elements.extend(
        args.provider_issuers
            .iter()
            .zip(&args.provider_ids)
            .map(|(issuer, id)| GrantElement::Identifier {
                code: PROVIDER.to_owned(),
                issuer: issuer.trim().to_owned(),
                id: id.trim().to_owned(),
            }),
    );
    Ok(elements)
}

/// The `PERSON` the Basic user `user` binds to: the one live `PERSON`
/// carrying the binding key `[[authz.party_binding.basic_user]]` maps it by,
/// read from the binding side table of `pools`.
///
/// # Errors
/// No mapping names `user`, no `[auth.issuer.<name>.party]` table names the key's
/// issuer, no live `PERSON` or more than one carries the key, or the party
/// store fails.
async fn basic_user_person(
    user: &str,
    config: &FerroEhrConfig,
    pools: &DomainPools,
) -> anyhow::Result<uuid::Uuid> {
    let mapped = config
        .authz
        .party_binding
        .basic_user
        .iter()
        .find(|mapped| mapped.user == user)
        .with_context(|| format!("no [[authz.party_binding.basic_user]] maps {user:?}"))?;
    let resolved = config
        .resolve_auth()
        .context("resolving [auth] for the binding key")?;
    let identifier_type = resolved
        .party
        .iter()
        .find(|table| table.identifier_issuer == mapped.key_issuer)
        .map(|table| table.identifier_type.clone())
        .with_context(|| {
            format!(
                "no party table names the identifier issuer {:?} of {user:?}",
                mapped.key_issuer
            )
        })?;
    let today = jiff::ZonedDateTime::now()
        .with_time_zone(jiff::tz::TimeZone::UTC)
        .date()
        .to_string();
    let mut conn = ferroehr::db::acquire::acquire(&pools.party)
        .await
        .context("connecting to the party store")?;
    let rows = ferroehr::party_binding::lookup::key_rows(
        &mut conn,
        &mapped.key_issuer,
        &identifier_type,
        &mapped.key,
        &today,
    )
    .await
    .context("reading the binding key")?;
    let live: Vec<uuid::Uuid> = rows
        .iter()
        .filter(|row| row.live)
        .map(|row| row.party_id)
        .collect();
    match live.as_slice() {
        [person] => Ok(*person),
        [] => {
            anyhow::bail!("no PERSON carries the binding key of {user:?} yet: provision it first")
        }
        _ => anyhow::bail!("more than one PERSON carries the binding key of {user:?}"),
    }
}

/// The SCIM clients the provenance rule names, read from the `scim_provision`
/// grants of the party store `pools` serves.
///
/// # Errors
/// The party store fails.
async fn scim_clients(pools: &DomainPools) -> anyhow::Result<Vec<(String, String)>> {
    ferroehr::party_binding::grants::store::provisioning_clients(&pools.party)
        .await
        .context("reading the SCIM clients from the scim_provision grants")
}

/// The provenance rule's input from the configuration and `args`: the key
/// types, the mapped Basic users, the administrators and the declared
/// migrations; the SCIM clients come from the party store.
///
/// # Errors
/// `[auth]` does not resolve.
fn provenance_input(args: &ProvenanceArgs, config: &FerroEhrConfig) -> anyhow::Result<CheckInput> {
    let resolved = config
        .resolve_auth()
        .context("resolving [auth] for the party mapping")?;
    Ok(CheckInput {
        key_types: resolved
            .party
            .iter()
            .map(|table| {
                (
                    table.identifier_issuer.clone(),
                    table.identifier_type.clone(),
                )
            })
            .collect::<BTreeMap<_, _>>(),
        scim_clients: Vec::new(),
        basic_users: config
            .authz
            .party_binding
            .basic_user
            .iter()
            .map(|user| BasicUser {
                user: user.user.clone(),
                key_issuer: user.key_issuer.clone(),
                key: user.key.clone(),
            })
            .collect(),
        administrators: args
            .admins
            .iter()
            .map(|party| Administrator::Party(*party))
            .chain(args.admin_keys.chunks(2).filter_map(|pair| match pair {
                [issuer, key] => Some(Administrator::Key {
                    issuer: issuer.clone(),
                    key: key.clone(),
                }),
                _ => None,
            }))
            .collect(),
        migrations: args.migrations.clone(),
        expected: None,
        provisional_report_after: config.authz.party_binding.provisional_report_after,
        jit_issuers: ferroehr::config::binding::jit::login_issuers(&resolved),
        today: ferroehr::support::today_utc().to_string(),
    })
}

/// The service over `pools` with the configured mapping installed, once the
/// mapping is judged against its templates.
///
/// # Errors
/// A selector path that does not compile, a template the mapping cannot
/// use, or a definition store failure.
/// The service [`judged`] over `pools`, its commits recorded by the
/// configured audit trail, and the handle that drains the trail.
///
/// # Errors
/// As [`judged`].
async fn audited(
    pools: &DomainPools,
    config: &FerroEhrConfig,
) -> anyhow::Result<(
    FerroEhrService,
    Option<ferroehr::system_log::sender::AuditHandle>,
)> {
    let (sender, handle) =
        crate::start_audit(&config.audit_section(), &pools.clinical, &pools.audit).await?;
    let mut service = judged(pools, config).await?;
    if let Some(sender) = sender {
        service = service.with_audit(sender);
    }
    Ok((service, handle))
}

async fn judged(pools: &DomainPools, config: &FerroEhrConfig) -> anyhow::Result<FerroEhrService> {
    let service = install(
        FerroEhrService::new(pools)
            .with_system_id(config.api.system_id())
            .with_basic_issuer(config.api.basic_issuer()),
        config,
    )?;
    let errors = service
        .party_mapping_errors(&config.authz.party_binding.sections())
        .await?;
    anyhow::ensure!(
        errors.is_empty(),
        "[authz.party_binding] is refused: {}",
        errors.join("; ")
    );
    Ok(service)
}
