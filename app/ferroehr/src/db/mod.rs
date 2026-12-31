// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `PostgreSQL` bootstrap: connection settings, pool construction, and the
//! per-schema migration sequence.
//!
//! No openEHR spec governs the persistence mechanism; the storage substrate is
//! our own PG19-native design. This module is the single place the rest of the
//! crate obtains a database handle. [`DbConfig`] (the `[database]` config section)
//! carries the shared DSN and the pool tuning; [`domain::DomainDsn`] (each
//! `[database.<domain>]` section) carries one DSN per storage domain, each defaulting to
//! the shared one. [`connect_domains`] opens the three pools
//! ([`domain::DomainPools`]) and [`prepare`] brings each database they reach to
//! the state this build requires — on the migration DSN
//! ([`DbConfig::migrate_dsn`]) for every domain that reaches the same database
//! it does, a credential a deployment may name because preparation spans every
//! schema of a database while each runtime credential holds one domain. The domains differ in the
//! `search_path` their connections carry, so one set of storage functions
//! serves them all. [`verify_domain_isolation`] is the boot gate that refuses
//! to serve when the runtime roles can read across those boundaries, when two
//! separately-configured domains turn out to authenticate as one role, or —
//! under `deployment.profile = "production"` — when a domain role is missing
//! altogether. The `sea-query` identifier vocabulary for the live schema lives
//! in [`iden`]. This is the defining module for the whole bootstrap surface,
//! with no re-exports.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "owner-approved 2026-08-03 (#1694 family 8, OpenAPI schema literals): the \
                  schemars derive builds the JSON Schema of this module's configuration type \
                  with serde_json::Map, which no item-level attribute reaches"
    )
)]

pub mod acquire;
pub mod domain;
mod door;
pub mod erase_fence;
pub mod iden;
pub mod lock_wait;
pub mod parent_statistics;
pub mod pool;
pub mod pool_name;
mod retired;
pub mod server_version;
mod session;
mod session_kept;
pub mod snapshot;
pub mod unkept;
mod verifier;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sqlx::migrate::Migrator;
use sqlx::postgres::PgConnectOptions;
use sqlx::{Connection, PgConnection, PgPool};

use crate::config::deployment::DeploymentProfile;
use crate::db::acquire::acquire;
use crate::db::domain::{Domain, DomainDsn, DomainLayout, DomainPools};
use crate::db::lock_wait::LockWaits;
use ferrohealth_config::units;
use ferrohealth_secret::secret_url::SecretUrl;

// ── Settings — the `[database]` config section ─────────────────────────────────────

/// The zero-config dev DSN (matches the compose dev stack). Production MUST
/// override it; the boot path warns prominently when
/// [`DbConfig::is_dev_default`] holds.
pub const DEFAULT_URL: &str = "postgres://ferroehr:ferroehr@localhost:5432/ferroehr";

/// What the server does about schema migrations when it boots.
///
/// Migrations are DDL, so a self-migrating server must authenticate as a role
/// that can execute DDL — and a role that can rewrite the schema is a role an
/// application-level SQL flaw can rewrite the schema with. This setting is how
/// a deployment opts out of that: the schema is applied out of band by the
/// migrator role, and the server connects as the DML-only `ferroehr_clinical` role.
///
/// No openEHR spec governs migration mechanics or database roles — our own
/// design/extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum MigrationMode {
    /// Apply the embedded migrations at boot, then verify (the default, and
    /// what makes an empty configuration boot against an empty database).
    #[default]
    Apply,
    /// Never issue DDL: verify that the database already carries exactly this
    /// build's migrations, and refuse to serve when it does not.
    Verify,
}

/// Connection settings for the application `PostgreSQL` database — the `[database]`
/// section of the one config tree ([`crate::config::FerroEhrConfig`]), with no
/// loader of its own.
///
/// No openEHR spec governs persistence — our own design. The DSN is a
/// [`SecretUrl`]: its embedded credentials are redacted from every rendering
/// (`Debug`, `/management/env`, `config check`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct DbConfig {
    /// `PostgreSQL` connection DSN (`postgres://user:pass@host:port/db`).
    /// Credentials are redacted from every rendering ([`SecretUrl`]).
    pub url: SecretUrl,
    /// Path to a file holding the DSN, read at boot in place of [`Self::url`].
    ///
    /// The route for a deployment that mounts its database credential as a file
    /// rather than passing it as an environment value, which is readable through
    /// `/proc/<pid>/environ` and inherited by every child process. Setting both
    /// this and a non-default `url` is a boot error.
    pub url_file: Option<PathBuf>,
    /// DSN that schema preparation ([`prepare`]) authenticates as; unset (the
    /// default) reuses [`Self::url`].
    ///
    /// Preparing the schema spans EVERY schema, whatever [`Self::migrations`]
    /// says: `apply` issues the DDL of all five migration sets, and `verify`
    /// reads all five `_sqlx_migrations` bookkeeping tables. A runtime
    /// credential that holds one pseudonymisation domain can do neither, so
    /// under the separated-role posture this key is what names the credential
    /// that can, while the pools stay narrow. It is used for that one boot
    /// step on a connection that is closed again — no pool is ever held on it,
    /// and no request is ever served through it. No openEHR spec governs
    /// migration mechanics or database roles — our own design/extension.
    pub migrate_url: Option<SecretUrl>,
    /// Path to a file holding [`Self::migrate_url`], read at boot in place of
    /// it — the mounted-secret route, as [`Self::url_file`] is for the
    /// clinical DSN. Setting both is a boot error.
    pub migrate_url_file: Option<PathBuf>,
    /// DSN the policy listeners hold their `LISTEN` sessions on, for every
    /// domain on [`Self::url`]; unset reuses [`Self::url`].
    ///
    /// The listeners of one database share one connection of their own, apart
    /// from the pools, for as long as they listen, so a deployment whose pools
    /// go through a pooler or a proxy may point this key at the primary. The
    /// connection keeps its session, as every other does. No openEHR spec
    /// governs the process model: our own design (#5589).
    pub listen_url: Option<SecretUrl>,
    /// Path to a file holding [`Self::listen_url`], read at boot in place of
    /// it. Setting both is a boot error.
    pub listen_url_file: Option<PathBuf>,
    /// The most connections this instance opens to `PostgreSQL` while it
    /// serves: its three pools, the audit runtime's
    /// [`pool::AUDIT_RUNTIME_POOL`] and its listener sessions together.
    ///
    /// The pools are sized inside it ([`Self::pool_size`]), and a
    /// [`Self::max_connections`] that does not fit is refused at load. The
    /// default of 40 lets two instances and their tools share `PostgreSQL`'s
    /// default `max_connections` of 100, less its three reserved slots. No
    /// openEHR spec governs connection handling: our own design (#5845).
    pub connection_budget: u32,
    /// Upper bound of each domain's connection pool (clinical, party and
    /// audit each have one). Unset, it follows the instance: four per core
    /// the process may run on, at least 10 ([`pool::POOL_PER_CORE`],
    /// [`pool::POOL_FLOOR`]), within the share of
    /// [`Self::connection_budget`] each pool gets, and the server bounds it by
    /// `server.max_concurrent_requests`, since a request holds at most one
    /// connection of a pool.
    ///
    /// The need is the arrival rate times how long a request holds a
    /// connection (`db_pool_hold_duration`) times a burst factor. No openEHR
    /// spec governs connection handling: our own design (#5774).
    pub max_connections: Option<u32>,
    /// Connections each pool keeps open while idle. The server opens them
    /// before it answers ready, so an instance started under load serves its
    /// first requests without opening connections; unset, the server keeps
    /// every connection of the pool, and a one-shot command opens what it
    /// uses.
    pub min_connections: Option<u32>,
    /// How long to wait for a free connection before failing.
    pub acquire_timeout: units::Duration,
    /// `statement_timeout` and `idle_in_transaction_session_timeout` applied
    /// to every pooled connection; `"0s"` leaves the server defaults.
    ///
    /// The backstop the request timeout cannot be: a request over the HTTP
    /// timeout is answered `408` by dropping the handler future, which does not
    /// cancel the statement PostgreSQL runs
    /// (<https://www.postgresql.org/docs/18/runtime-config-client.html>).
    ///
    /// Set ABOVE the AQL engine's own budget
    /// ([`crate::service::query::config::QueryConfig::timeout`]) so the
    /// engine's typed refusal fires first and this only catches what the engine
    /// does not govern. The idle bound serves the access fences (#6851). No
    /// openEHR spec governs it — our own design.
    pub statement_timeout: units::Duration,
    /// Whether the server applies its embedded migrations at boot
    /// ([`MigrationMode`]).
    ///
    /// `apply` (the default) keeps a fresh checkout and a fresh database
    /// working with no configuration at all. `verify` is the least-privilege
    /// production posture: the DSN may then authenticate as a role with no DDL
    /// rights, and the server refuses to boot against a database that is not
    /// already migrated to exactly this build.
    pub migrations: MigrationMode,
    /// `[database.clinical]`: the clinical record's own DSN and the
    /// credential that prepares its database.
    pub clinical: DomainDsn,
    /// `[database.party]`: the identities' own DSN and the credential that
    /// prepares their database.
    pub party: DomainDsn,
    /// `[database.audit]`: the audit repository's own DSN and the credential
    /// that prepares its database.
    pub audit: DomainDsn,
}

impl Default for DbConfig {
    fn default() -> Self {
        Self {
            url: SecretUrl::new(DEFAULT_URL),
            url_file: None,
            migrate_url: None,
            migrate_url_file: None,
            listen_url: None,
            listen_url_file: None,
            // Two instances, 76 connections, inside PostgreSQL's default of
            // 100 less its three reserved slots, with 21 left for tools (#5845).
            connection_budget: 40,
            // Unset: sized from the instance's cores within the budget, and one
            // connection per core opened before the server answers ready (#5774).
            max_connections: None,
            min_connections: None,
            acquire_timeout: units::Duration::from_secs(30),
            // Twice the engine's own 30 s budget, so the engine refuses first
            // and this remains a backstop rather than the primary control.
            statement_timeout: units::Duration::from_mins(1),
            migrations: MigrationMode::Apply,
            clinical: DomainDsn::default(),
            party: DomainDsn::default(),
            audit: DomainDsn::default(),
        }
    }
}

impl DbConfig {
    /// Settings for `url` with defaults for everything else.
    #[must_use]
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: SecretUrl::new(url.into()),
            ..Self::default()
        }
    }

    /// Whether the DSN is the built-in dev default (no operator override). The
    /// boot path logs a prominent warning in this case so a production
    /// deployment never silently runs against the dev database.
    #[must_use]
    pub fn is_dev_default(&self) -> bool {
        self.url.expose() == DEFAULT_URL
    }

    /// The DSN schema preparation connects with: [`Self::migrate_url`] when
    /// the deployment names a credential for it, else [`Self::url`].
    #[must_use]
    pub fn migrate_dsn(&self) -> &str {
        self.migrate_url
            .as_ref()
            .map_or_else(|| self.url.expose(), SecretUrl::expose)
    }

    /// Whether schema preparation authenticates as its own database role
    /// (a distinct DSN), rather than as the clinical runtime one.
    #[must_use]
    pub fn migrator_is_separated(&self) -> bool {
        self.migrate_url.is_some()
    }
}

// ── Error ────────────────────────────────────────────────────────────────────

/// Errors produced by the persistence foundation.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    /// A driver/pool/query error from `sqlx`, carried as the source and kept
    /// out of this variant's own message.
    #[error("database operation failed")]
    Sqlx(#[from] sqlx::Error),

    /// No connection could be obtained from the pool; the pool's error is the
    /// source.
    #[error(transparent)]
    Acquire(#[from] acquire::AcquireError),

    /// A schema migration failed to apply; the migrator's error is the source.
    #[error("applying the schema migrations failed")]
    Migrate(#[from] sqlx::migrate::MigrateError),

    /// A migration could not have a lock another session holds, and gave up
    /// after minutes; the last refusal is the source.
    #[error(
        "migration `{migration}` could not have its lock and was not applied: {waited}. Nothing of \
         it was written. End that transaction or let it end, then start again"
    )]
    MigrationBlocked {
        /// The migration that waits, as `<schema>/<number>`, or the schema
        /// alone when the lock was not one of a migration file.
        migration: String,
        /// Whom it waited for.
        waited: lock_wait::Waited,
        /// The refusal of the last attempt.
        source: sqlx::migrate::MigrateError,
    },

    /// The database does not carry exactly this build's migrations, and
    /// [`MigrationMode::Verify`] forbids applying them; the divergence found is
    /// the source.
    #[error(
        "the database is not migrated to this build. \
         [database] migrations is `verify`, so this server will not issue DDL: apply the \
         migrations out of band with the migrator role, then start it again"
    )]
    SchemaNotReady(#[source] SchemaMismatch),

    /// The credential preparing the schema cannot read a migration set's
    /// bookkeeping at all, so the migration state is unknown rather than
    /// wrong.
    #[error(
        "database role `{role}` cannot read the migration state of schema `{schema}`: \
         preparing the schema reads every schema's `_sqlx_migrations` bookkeeping table, and \
         this credential holds no privilege on `{schema}`. Under the separated-domain posture \
         no runtime credential ever can, because each holds one domain: point `[database] \
         migrate_url` (or `migrate_url_file`) at the credential that prepares the schema — \
         unset, it falls back to `[database] url` — and, for a domain in a database of its own, \
         `[database.<domain>] migrate_url` at that database's migration credential"
    )]
    SchemaUnreadable {
        /// The schema whose migration bookkeeping could not be read.
        schema: String,
        /// The database role the refused connection authenticates as.
        role: String,
        /// `PostgreSQL`'s own refusal (`SQLSTATE` 42501).
        #[source]
        source: sqlx::Error,
    },

    /// A domain's database runs a `PostgreSQL` older than
    /// [`server_version::MINIMUM`].
    #[error(
        "the {domain} database runs PostgreSQL server_version_num {found}, and FerroEHR needs \
         {required} or newer"
    )]
    UnsupportedServer {
        /// The domain whose pool reached the server.
        domain: Domain,
        /// The `server_version_num` the server reported.
        found: i32,
        /// [`server_version::MINIMUM`].
        required: i32,
    },

    /// A domain's connections do not keep what their session sets, which every
    /// statement reads its schema and its time limit from.
    #[error(
        "the {domain} database is reached over connections that do not keep their session \
         settings, which FerroEHR needs: connect to PostgreSQL directly or through a pooler in \
         session mode (https://ferroehr.eu/docs/latest/installation/several-instances.html)"
    )]
    SessionNotKept {
        /// The domain whose pool reached the server.
        domain: Domain,
    },

    /// The database was made by a version before 6, whose migration sets this
    /// build does not carry.
    #[error(
        "this database was made by a FerroEHR version before 6 (its schema `{schema}` carries \
         the migration bookkeeping of one), and version 6 needs a new, empty database"
    )]
    BeforeVersion6 {
        /// The schema whose migration bookkeeping was found.
        schema: &'static str,
    },

    /// A runtime role can read a relation belonging to a pseudonymisation
    /// domain it does not own.
    #[error(
        "the pseudonymisation boundary is not enforced by the database: role `{role}` can reach \
         the {kind} `{relation}`, which belongs to another domain. The clinical record, the \
         identity of its subject, and the map between them must not be reachable by one \
         credential (GDPR Art. 4(5) and \
         Art. 32(1)(a); no openEHR spec governs database roles — our own design). Remedy: \
         `REVOKE ALL ON {relation} FROM {role}` — and, for a function, `REVOKE EXECUTE ON \
         FUNCTION {relation} FROM PUBLIC`, since PUBLIC holds EXECUTE by default \
         (https://www.postgresql.org/docs/18/sql-grant.html)"
    )]
    DomainIsolationBreached {
        /// The runtime role holding the privilege it must not hold.
        role: String,
        /// What kind of object it reaches (`table`, `view`, `sequence`, …).
        kind: String,
        /// The schema-qualified object it reaches.
        relation: String,
    },

    /// The schema `party_door` holds something other than its one function,
    /// or that function does not run as its owner with a fixed `search_path`
    /// (#6320).
    #[error(
        "the party door is not the one function it must be: `{object}` {problem}. The schema \
         `party_door` may hold only `party_revisions(pg_snapshot)`, SECURITY DEFINER with a fixed \
         search_path, since the clinical roles may run what it holds (no openEHR spec governs \
         database roles: our own design). Remedy: drop the object, or recreate the function \
         from the party migrations"
    )]
    PartyDoorBreached {
        /// The schema-qualified object.
        object: String,
        /// What is wrong with it.
        problem: &'static str,
    },

    /// The schema `clinical_door` holds something other than its two
    /// functions and its view, one of the functions does not run as its owner
    /// with a fixed `search_path`, or the view does not read with its owner's
    /// rights (#6320, #6851, #8562).
    #[error(
        "the clinical door is not the two functions and the view it must be: `{object}` {problem}. The schema \
         `clinical_door` may hold only `policy_revisions()` and `raise_fences(bytea[], bigint[], xid8[], bigint, bigint)`, \
         each SECURITY DEFINER with a fixed search_path, and the view `policy_revisions` of the columns `policy` and \
         `definitions`, which reads the two counters alone, without `security_invoker`, since the party roles may use what it holds (no openEHR spec governs \
         database roles: our own design). Remedy: drop the object, or recreate it \
         from the clinical migrations"
    )]
    ClinicalDoorBreached {
        /// The schema-qualified object.
        object: String,
        /// What is wrong with it.
        problem: &'static str,
    },

    /// A database lacks a function or view of the door its clinical or party set opens,
    /// as one restored from a dump that left the door's schema out does (#8366).
    #[error(
        "the database lacks {missing}, which the server calls. The rows are whole: a restored dump \
         left the schema `{schema}` out, which holds no data. Remedy: restore a dump \
         that holds it, or follow \
         https://ferroehr.eu/docs/latest/database-operations.html#a-dump-without-the-two-door-schemas"
    )]
    DoorMissing {
        /// The door's schema.
        schema: &'static str,
        /// The schema-qualified functions and views that are absent, comma-separated.
        missing: String,
    },

    /// Another session is still connected to a database an erase would drop
    /// schemas in, so nothing was erased.
    #[error(
        "nothing was erased: other sessions are still connected to database `{database}` \
         ({sessions}). Stop every FerroEHR server and job that connects to it, then run the \
         erase again"
    )]
    SessionsConnected {
        /// The database's name.
        database: String,
        /// The sessions found connected.
        sessions: erase_fence::ConnectedSessions,
    },

    /// The access fence key could not be read or drawn while the party set
    /// was prepared (#6851).
    #[error("the access fence key of the party store could not be prepared")]
    FenceKey(#[source] crate::storage::error::StorageError),

    /// Two domains a deployment placed on different DSNs authenticate as one
    /// database role, so the separation it configured does not exist.
    #[error(
        "the `{domain}` and `{other}` domains are configured on separate DSNs but both \
         authenticate as database role `{role}`, so one credential still holds both domains and \
         the separation is only apparent. Give each domain a login role of its own — a member of \
         that domain's runtime role and of no other (GDPR Art. 4(5) and Art. 32(1)(a); no openEHR \
         spec governs database roles — our own design)"
    )]
    DomainRoleShared {
        /// One of the two domains.
        domain: Domain,
        /// The other.
        other: Domain,
        /// The role both sessions authenticate as.
        role: String,
    },

    /// A domain's runtime role does not exist, under a profile that requires
    /// the grants to be real.
    #[error(
        "database role `{role}` does not exist, so the `{domain}` domain's grants separate \
         nothing and this check has nothing to measure. deployment.profile = \"production\" \
         requires the runtime roles to exist: the migrations create them only when the migrator \
         holds CREATEROLE, so provision them (CREATE ROLE {role} NOLOGIN NOINHERIT) and grant \
         each pool's login role membership in exactly one of them"
    )]
    DomainRoleMissing {
        /// The absent role.
        role: String,
        /// The domain it serves.
        domain: Domain,
    },

    /// The role that reads the migration bookkeeping reaches something else as
    /// well (#8391).
    #[error(
        "database role `ferroehr_verifier` reaches `{relation}`, and it may only read which \
         migrations ran: a server on `[database] migrations = \"verify\"` holds a login of it, so that no \
         credential of the serving process can change a schema. Remedy: `REVOKE ALL ON {relation} \
         FROM ferroehr_verifier`, and for a `_sqlx_migrations` table grant `SELECT` again (no openEHR \
         spec governs database roles: our own design)"
    )]
    VerifierReachesMore {
        /// The schema-qualified relation it reaches.
        relation: String,
    },

    /// A runtime role can write a migration bookkeeping table.
    #[error(
        "database role `{role}` can write the migration bookkeeping table `{relation}`, which \
         `[database] migrations = \"verify\"` compares against this build's migrations: a runtime \
         credential able to rewrite it can make an unmigrated or altered database pass that \
         check. Remedy: `REVOKE ALL ON {relation} FROM {role}; GRANT SELECT ON {relation} TO \
         {role}` (no openEHR spec governs database roles — our own design)"
    )]
    BookkeepingWritable {
        /// The runtime role holding a write privilege on the bookkeeping.
        role: String,
        /// The schema-qualified bookkeeping table.
        relation: String,
    },

    /// A domain's `[database.<domain>] migrate_url` credential reaches a different
    /// database from the one the domain is served from.
    #[error(
        "`[database.{domain}] migrate_url` reaches a different database from `[database.{domain}] \
         url`: the migration credential prepares the database the {domain} domain lives in, so it \
         must reach the same one. Point both at that database"
    )]
    DomainMigratorElsewhere {
        /// The domain whose two credentials disagree.
        domain: Domain,
    },
}

/// How a database's recorded migration state differs from the one this binary
/// embeds.
///
/// Each variant names a distinct operational situation, so a caller can branch
/// on it rather than match a message: an unmigrated database, a database behind
/// the binary, a database ahead of it, and a database whose bookkeeping is
/// damaged.
#[derive(Debug, thiserror::Error)]
pub enum SchemaMismatch {
    /// The schema carries no `_sqlx_migrations` table at all.
    #[error("schema `{schema}` has never been migrated")]
    NeverMigrated {
        /// The `PostgreSQL` schema that carries the migration set.
        schema: String,
    },

    /// Migrations this binary embeds are absent from the database.
    #[error(
        "schema `{schema}` is missing migration(s) {versions:?} — the database is older than this build"
    )]
    Missing {
        /// The `PostgreSQL` schema that carries the migration set.
        schema: String,
        /// The absent migration versions, ascending.
        versions: Vec<i64>,
    },

    /// A migration is recorded as having failed partway through.
    #[error("schema `{schema}` records migration {version} as failed")]
    Failed {
        /// The `PostgreSQL` schema that carries the migration set.
        schema: String,
        /// The failed migration's version.
        version: i64,
    },

    /// A migration was applied from source text this binary does not carry.
    #[error("schema `{schema}` applied migration {version} from different source text")]
    ChecksumMismatch {
        /// The `PostgreSQL` schema that carries the migration set.
        schema: String,
        /// The diverging migration's version.
        version: i64,
    },

    /// The database carries migrations this binary does not know about.
    #[error(
        "schema `{schema}` carries migration(s) {versions:?} — the database is newer than this build"
    )]
    Ahead {
        /// The `PostgreSQL` schema that carries the migration set.
        schema: String,
        /// The unknown migration versions, ascending.
        versions: Vec<i64>,
    },
}

// ── Pool ─────────────────────────────────────────────────────────────────────

/// Create one domain's connection pool.
///
/// Every physical connection is initialized with that domain's search path
/// ([`Domain::search_path`]) so queries can use unqualified table names, as the
/// schema expects, and with no other domain's schema on it — a query issued
/// here against another domain's relation fails to resolve rather than quietly
/// crossing the pseudonymisation boundary. The DSN is
/// `[database.<domain>] url` when the deployment gives the domain one, and
/// `[database] url` otherwise: the schema separation is unconditional, the credential
/// separation is the deployment's choice.
///
/// # Errors
///
/// Returns [`DbError::Sqlx`] when the DSN does not parse as a `PostgreSQL`
/// URL, the initial connection fails (unreachable host, refused
/// authentication, unknown database), or the session-setup statements fail on
/// that first connection.
pub async fn connect_domain(settings: &DbConfig, domain: Domain) -> Result<PgPool, DbError> {
    let options = settings
        .dsn(domain)
        .parse::<PgConnectOptions>()?
        .statement_cache_capacity(pool::STATEMENT_CACHE);
    let pool = pool::options(settings, domain)
        .connect_with(options)
        .await?;
    pool_name::name(&pool, pool_name::PoolName::Domain(domain));
    Ok(pool)
}

/// Create all three domain pools.
///
/// The boot path's one call: every domain gets its own pool, its own
/// `search_path` and — where the deployment named one — its own credential.
///
/// # Errors
///
/// Whatever [`connect_domain`] returns, for the first domain that cannot
/// connect.
pub async fn connect_domains(settings: &DbConfig) -> Result<DomainPools, DbError> {
    Ok(DomainPools {
        clinical: connect_domain(settings, Domain::Clinical).await?,
        party: connect_domain(settings, Domain::Party).await?,
        audit: connect_domain(settings, Domain::Audit).await?,
    })
}

/// A pool for `domain` over the DSN an existing pool holds, for a caller with
/// a [`PgPool`] and no configuration.
///
/// It is built lazily from the pool's connect options, so
/// [`crate::service::FerroEhrService::new`] stays synchronous and opens no
/// connection, with the pool defaults. A deployment that tunes its pools
/// supplies them through
/// [`crate::service::FerroEhrService::with_demographic_pool`] and its
/// siblings.
#[must_use]
pub fn domain_pool_from(pool: &PgPool, domain: Domain) -> PgPool {
    let defaults = DbConfig::default();
    let options = pool.connect_options();
    let pool = pool::options(&defaults, domain)
        .min_connections(0)
        .connect_lazy_with(PgConnectOptions::clone(&options));
    pool_name::name(&pool, pool_name::PoolName::Domain(domain));
    pool
}

// ── Migrations ───────────────────────────────────────────────────────────────

/// The `ext` schema: the runtime roles, our openEHR support functions
/// (`openehr_magnitude` and its ISO-8601 helpers) and the deployment posture.
/// Runs first, so every later set finds its roles and helpers in place.
static EXT_MIGRATOR: Migrator = sqlx::migrate!("migrations/ext");

/// The `clinical` schema — the clinical pseudonymisation domain: the EHR-owned
/// versioned objects, the append-only `version` store with its `vo_head`, the
/// decomposed `node` table, and the supporting relations. No openEHR spec
/// governs the physical schema; the change-control semantics it realizes are
/// RM common `master06-change_control_package.adoc`.
static CLINICAL_MIGRATOR: Migrator = sqlx::migrate!("migrations/clinical");

/// The `party` schema — the demographic pseudonymisation domain: PARTY
/// versioned objects and their change control, physically separated from the
/// clinical schema so no runtime role reads both (GDPR Art. 4(5) and
/// Art. 32(1)(a); no openEHR spec governs storage layout — our own design).
/// Its change-control and node relations are rendered from the same DDL
/// template as the clinical ones, so the two cannot drift. Runs after
/// `clinical`, because its grants revoke each domain's roles from the other's
/// schema and both must exist.
static PARTY_MIGRATOR: Migrator = sqlx::migrate!("migrations/party");

/// The `audit` schema — the local IHE ATNA Audit Record Repository (the
/// `audit_event` table and its tamper chain). Strictly outside the EHR content
/// (BASE `architecture_overview/master07-security.adoc` §Access logging:
/// in-system access logs, never part of the EHR proper).
static AUDIT_MIGRATOR: Migrator = sqlx::migrate!("migrations/audit");

/// The migrator for one domain's set, paired with the schema that carries its
/// `_sqlx_migrations` bookkeeping table.
const fn domain_migrator(domain: Domain) -> (&'static str, &'static Migrator) {
    match domain {
        Domain::Clinical => ("clinical", &CLINICAL_MIGRATOR),
        Domain::Party => ("party", &PARTY_MIGRATOR),
        Domain::Audit => ("audit", &AUDIT_MIGRATOR),
    }
}

/// The schemas a database's preparation creates, in [`Domain::ALL`] order:
/// each set's own, and each schema a set's statements name
/// ([`Domain::names_schemas_of`]).
fn bootstrap_schemas(sets: &[Domain]) -> Vec<Domain> {
    let mut schemas: Vec<Domain> = sets.to_vec();
    for set in sets {
        for named in set.names_schemas_of() {
            if !schemas.contains(named) {
                schemas.push(*named);
            }
        }
    }
    schemas.sort_unstable();
    schemas
}

/// Bootstrap done outside the migrations, for a database where `sets` apply:
/// the `ext` schema and the schemas [`bootstrap_schemas`] names.
///
/// Every test proves it: `testkit` builds its template databases by running
/// exactly this path, over every set, against a fresh database.
fn bootstrap_statements(sets: &[Domain]) -> Vec<String> {
    let mut statements = vec!["CREATE SCHEMA IF NOT EXISTS ext".to_owned()];
    statements.extend(
        bootstrap_schemas(sets)
            .into_iter()
            .map(|domain| format!("CREATE SCHEMA IF NOT EXISTS {}", domain.as_str())),
    );
    statements
}

/// A stable fingerprint of the complete embedded migration state: the
/// bootstrap statements plus every migrator's (version, checksum) sequence,
/// in application order.
///
/// Two builds with identical migrations produce the same value; any migration
/// change produces a new one. Test infrastructure keys its migrated template
/// databases on this (no openEHR spec governs test infrastructure — our own
/// design).
#[must_use]
pub fn migration_fingerprint() -> String {
    // FNV-1a over the bootstrap text + each migration's version/checksum —
    // collision-resistant enough for a cache key with a handful of live
    // values, with no hashing dependency.
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(PRIME);
        }
    };
    for statement in bootstrap_statements(&Domain::ALL) {
        eat(statement.as_bytes());
    }
    for migrator in std::iter::once(&EXT_MIGRATOR)
        .chain(Domain::ALL.iter().map(|domain| domain_migrator(*domain).1))
    {
        for migration in migrator.iter() {
            eat(&migration.version.to_le_bytes());
            eat(&migration.checksum);
        }
    }
    format!("{hash:016x}")
}

/// Bootstrap schemas/extensions and apply every migration set on one
/// connection — the single-database sequence.
///
/// Each migrator runs on a connection whose `search_path` starts with its
/// target schema, so the unqualified DDL and that set's `_sqlx_migrations`
/// bookkeeping table land in the right schema (five independent bookkeeping
/// tables, one per set). Safe to call repeatedly: an already-applied migration
/// is skipped, and its recorded checksum is validated against the embedded
/// source.
///
/// The sequence runs on a connection **detached** from the pool and closed
/// afterwards: the migrators mutate the session `search_path`, and a
/// mid-sequence failure must never return a connection with a non-standard
/// search path to the pool.
///
/// # Errors
///
/// Returns [`DbError::Acquire`] when no connection can be acquired within the
/// acquire timeout, [`DbError::Sqlx`] when a bootstrap/`search_path` statement
/// fails (e.g. the
/// role lacks `CREATE` on the database), and
/// [`DbError::Migrate`] when a migration fails to apply or an
/// already-applied migration fails checksum validation against the embedded
/// source.
pub async fn run_migrations(pool: &PgPool) -> Result<(), DbError> {
    let mut conn = acquire(pool).await?.detach();
    let outcome = apply_migrations(&mut conn, &pool.connect_options(), &Domain::ALL).await;
    close_quietly(conn).await;
    outcome
}

/// Open the one-shot connection one database's schema preparation runs on.
///
/// Preparation is a boot step rather than a serving path, so it takes a single
/// connection that is closed again instead of a pool held for the process
/// lifetime, and it carries none of the pools' session setup: no domain
/// `search_path` (the sequence sets its own per set, and the bookkeeping reads
/// are schema-qualified) and no `statement_timeout`, which is the backstop for
/// request-serving statements and would cancel a long migration partway
/// (<https://www.postgresql.org/docs/18/runtime-config-client.html>).
async fn migration_connection(dsn: &str) -> Result<PgConnection, DbError> {
    let conn = PgConnection::connect(dsn).await?;
    Ok(conn)
}

/// The credential one database is prepared on, best first.
///
/// The order is the preference when several domains of one database name
/// different credentials: the migration DSN of `[database]`, then a migration
/// credential named for the database in `[database.<domain>] migrate_url`, and a
/// runtime DSN only when the deployment named neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PreparationCredential {
    /// [`DbConfig::migrate_dsn`], for the database it reaches.
    Migrator,
    /// `[database.<domain>] migrate_url`, for the database that domain lives in.
    DomainMigrator,
    /// A relocated domain's own runtime DSN.
    Runtime,
}

/// One database's share of the preparation: the credential to connect on, and
/// the domains that live there.
#[derive(Debug)]
struct PreparationGroup {
    /// The DSN this database is prepared with.
    dsn: String,
    /// Which kind of credential [`Self::dsn`] is.
    credential: PreparationCredential,
    /// The domains resident in it, in [`Domain::ALL`] order.
    domains: Vec<Domain>,
}

/// The database a connection reaches: its cluster and the database inside it.
///
/// Read from the server rather than compared as DSN text, for the reason
/// [`cluster_identity`] gives: two DSNs can reach one database through
/// different host names, a proxy or a pooler, and two DSNs that differ only in
/// their credential always do. The database name completes the cluster
/// identifier, because two domains may be relocated to two databases of one
/// cluster.
async fn database_identity(conn: &mut PgConnection) -> Result<(String, String), DbError> {
    let identity: (String, String) = sqlx::query_as(
        "SELECT system_identifier::text, current_database()::text FROM pg_control_system()",
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(identity)
}

/// The database `dsn` reaches, read once per distinct DSN text.
async fn database_of(
    dsn: &str,
    seen: &mut Vec<(String, (String, String))>,
) -> Result<(String, String), DbError> {
    if let Some((_, identity)) = seen.iter().find(|(known, _)| known == dsn) {
        return Ok(identity.clone());
    }
    let mut conn = migration_connection(dsn).await?;
    let identity = database_identity(&mut conn).await;
    close_quietly(conn).await;
    let identity = identity?;
    seen.push((dsn.to_owned(), identity.clone()));
    Ok(identity)
}

/// Which credential prepares which domains, one group per database.
///
/// A domain's candidate credential is `[database.<domain>] migrate_url` when the
/// deployment names one, its own runtime DSN when it is relocated without one,
/// and the migration DSN ([`DbConfig::migrate_dsn`]) otherwise. Candidates are
/// then grouped by the DATABASE they reach, never by DSN text, and each
/// database is prepared on the best credential among its domains'
/// ([`PreparationCredential`]): the migration DSN prepares every domain in the
/// database it reaches, which is the whole of the separated-credential posture
/// on one database.
///
/// With nothing relocated and no domain migrator named, the plan is the one
/// database the migration DSN reaches, and no connection is opened.
///
/// # Errors
///
/// [`DbError::DomainMigratorElsewhere`] when a domain's migration credential
/// and its runtime DSN reach different databases, and [`DbError::Sqlx`] when a
/// connection or an identity read fails.
async fn preparation_plan(settings: &DbConfig) -> Result<Vec<PreparationGroup>, DbError> {
    let migration_dsn = settings.migrate_dsn();
    let candidates: Vec<(Domain, &str, PreparationCredential)> = Domain::ALL
        .into_iter()
        .map(|domain| {
            if let Some(dsn) = settings.domain_migrate_dsn(domain) {
                (domain, dsn, PreparationCredential::DomainMigrator)
            } else if settings.is_separated(domain) {
                (domain, settings.dsn(domain), PreparationCredential::Runtime)
            } else {
                (domain, migration_dsn, PreparationCredential::Migrator)
            }
        })
        .collect();
    if candidates
        .iter()
        .all(|(_, _, credential)| *credential == PreparationCredential::Migrator)
    {
        return Ok(vec![PreparationGroup {
            dsn: migration_dsn.to_owned(),
            credential: PreparationCredential::Migrator,
            domains: Domain::ALL.to_vec(),
        }]);
    }

    let mut seen = Vec::new();
    let migration_database = database_of(migration_dsn, &mut seen).await?;
    let mut plan: Vec<((String, String), PreparationGroup)> = Vec::new();
    for (domain, candidate, kind) in candidates {
        let database = database_of(candidate, &mut seen).await?;
        if kind == PreparationCredential::DomainMigrator && settings.is_separated(domain) {
            let served = database_of(settings.dsn(domain), &mut seen).await?;
            if served != database {
                return Err(DbError::DomainMigratorElsewhere { domain });
            }
        }
        let (dsn, credential) = if database == migration_database {
            (migration_dsn, PreparationCredential::Migrator)
        } else {
            (candidate, kind)
        };
        if let Some((_, group)) = plan.iter_mut().find(|(known, _)| *known == database) {
            group.domains.push(domain);
            if credential < group.credential {
                dsn.clone_into(&mut group.dsn);
                group.credential = credential;
            }
        } else {
            plan.push((
                database,
                PreparationGroup {
                    dsn: dsn.to_owned(),
                    credential,
                    domains: vec![domain],
                },
            ));
        }
    }
    let mut plan: Vec<PreparationGroup> = plan.into_iter().map(|(_, group)| group).collect();
    plan.sort_by(|a, b| a.domains.cmp(&b.domains));
    Ok(plan)
}

/// Applies the embedded migrations, one connection per database the domains
/// reach.
///
/// The `ext` set is applied in every such database, then each resident
/// domain's set, on the credential the plan chose for that
/// database: the migration DSN where it reaches it, a domain's
/// `[database.<domain>] migrate_url` credential elsewhere, and a relocated domain's
/// runtime DSN when neither is named.
///
/// # Errors
///
/// [`DbError::DomainMigratorElsewhere`] when a domain's migration credential
/// and its runtime DSN reach different databases, [`DbError::Sqlx`] when a DSN
/// does not parse, a connection fails, or a bootstrap statement is refused (a
/// credential without `CREATE` on the database or on a schema), and
/// [`DbError::Migrate`] when a migration fails to apply or an already-applied
/// one fails checksum validation.
pub async fn apply_schema(settings: &DbConfig) -> Result<(), DbError> {
    for group in preparation_plan(settings).await? {
        let options: PgConnectOptions = group.dsn.parse()?;
        let mut conn = migration_connection(&group.dsn).await?;
        let outcome = apply_migrations(&mut conn, &options, &group.domains).await;
        close_quietly(conn).await;
        outcome?;
    }
    Ok(())
}

/// Verifies the recorded migration state on every database the domains reach.
///
/// The bookkeeping comparison over one connection per database, on the
/// credential [`apply_schema`] would prepare it with: the check reads `ext`'s
/// and each resident set's `_sqlx_migrations` table, which no single-domain
/// runtime credential can do. Issues no DDL, so the credentials it names need
/// read access and nothing more.
///
/// # Errors
///
/// [`DbError::SchemaNotReady`] naming the first divergence found,
/// [`DbError::SchemaUnreadable`] when a credential cannot read a set's
/// bookkeeping at all, [`DbError::DomainMigratorElsewhere`] when a domain's
/// migration credential and its runtime DSN reach different databases, or
/// [`DbError::Sqlx`] when a connection or the read fails for any other reason.
pub async fn verify_schema(settings: &DbConfig) -> Result<(), DbError> {
    for group in preparation_plan(settings).await? {
        let mut conn = migration_connection(&group.dsn).await?;
        let outcome = verify_recorded_state(&mut conn, &group.domains).await;
        close_quietly(conn).await;
        outcome?;
    }
    Ok(())
}

/// One migration set's recorded level beside the level this build embeds.
///
/// No openEHR spec governs migration bookkeeping — our own design.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetLevel {
    /// The schema the set runs in, which also holds its bookkeeping table.
    pub schema: &'static str,
    /// The highest version the bookkeeping records as applied successfully;
    /// `None` when the schema has never been migrated.
    pub applied: Option<i64>,
    /// The highest version this build embeds; `None` for a set that embeds no
    /// migration.
    pub embedded: Option<i64>,
}

/// The migration levels of one database the domains reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DatabaseLevels {
    /// The domains resident in this database.
    pub domains: Vec<Domain>,
    /// The `ext` set, then each resident domain's set.
    pub sets: Vec<SetLevel>,
}

/// Reads the recorded migration level of every set in every database the
/// domains reach, issuing no DDL.
///
/// The read [`verify_schema`] does, summarized rather than judged: it connects
/// on the same credential per database as [`apply_schema`] (the migration DSN
/// in the database it reaches, a `[database.<domain>] migrate_url` credential or a
/// relocated domain's own DSN elsewhere), so the credentials it names need read
/// access to the bookkeeping and nothing more.
///
/// # Errors
///
/// [`DbError::SchemaUnreadable`] when a credential cannot read a set's
/// bookkeeping, [`DbError::DomainMigratorElsewhere`] when a domain's migration
/// credential and its runtime DSN reach different databases, or
/// [`DbError::Sqlx`] when a connection or a read fails for any other reason.
pub async fn schema_levels(settings: &DbConfig) -> Result<Vec<DatabaseLevels>, DbError> {
    let mut databases = Vec::new();
    for group in preparation_plan(settings).await? {
        let mut conn = migration_connection(&group.dsn).await?;
        let outcome = recorded_levels(&mut conn, &group.domains).await;
        close_quietly(conn).await;
        databases.push(DatabaseLevels {
            domains: group.domains,
            sets: outcome?,
        });
    }
    Ok(databases)
}

/// The `ext` set's level, then each named domain's, on one connection.
async fn recorded_levels(
    conn: &mut PgConnection,
    domains: &[Domain],
) -> Result<Vec<SetLevel>, DbError> {
    let mut sets = vec![set_level(&mut *conn, "ext", &EXT_MIGRATOR).await?];
    for domain in domains {
        let (schema, migrator) = domain_migrator(*domain);
        sets.push(set_level(&mut *conn, schema, migrator).await?);
    }
    Ok(sets)
}

/// One set's highest successfully applied version beside its embedded one.
async fn set_level(
    conn: &mut PgConnection,
    schema: &'static str,
    migrator: &Migrator,
) -> Result<SetLevel, DbError> {
    let embedded = migrator.iter().map(|migration| migration.version).max();
    let Some(bookkeeping) = bookkeeping_of(&mut *conn, schema).await? else {
        return Ok(SetLevel {
            schema,
            applied: None,
            embedded,
        });
    };
    let query = format!("SELECT max(version) FROM {bookkeeping} WHERE success");
    let applied: Option<i64> = match sqlx::query_scalar(sqlx::AssertSqlSafe(query))
        .fetch_one(&mut *conn)
        .await
    {
        Ok(applied) => applied,
        Err(error) => return Err(unreadable_bookkeeping(&mut *conn, schema, error).await),
    };
    Ok(SetLevel {
        schema,
        applied,
        embedded,
    })
}

/// Reads what the database layer can measure about a deployment's databases:
/// the cluster each domain pool reached, and the domains whose database schema
/// preparation reaches on a runtime credential.
///
/// The facts [`crate::config::deployment::DeploymentPosture::evaluate`] reads
/// beside the configuration. No openEHR spec governs deployment posture — our
/// own design/extension.
///
/// # Errors
///
/// [`DbError::Sqlx`] when a pool cannot read its cluster identity or a
/// migration connection cannot be opened, and whatever
/// [`domains_prepared_on_a_runtime_credential`] returns.
pub async fn database_facts(
    settings: &DbConfig,
    pools: &DomainPools,
) -> Result<crate::config::deployment::DatabaseFacts, DbError> {
    let clusters = crate::config::deployment::ClusterIdentities {
        clinical: Some(cluster_identity(&pools.clinical).await?),
        party: Some(cluster_identity(&pools.party).await?),
        audit: Some(cluster_identity(&pools.audit).await?),
    };
    Ok(crate::config::deployment::DatabaseFacts {
        clusters,
        prepared_on_runtime_credential: domains_prepared_on_a_runtime_credential(settings).await?,
    })
}

/// Close a detached connection, reporting a failure to close as a trace event
/// rather than as the operation's outcome: the work is already done, and a
/// failed close must not mask its result.
async fn close_quietly(conn: PgConnection) {
    if let Err(error) = conn.close().await {
        tracing::debug!(%error, "closing the migration connection failed");
    }
}

/// Brings every database the domains reach to the state this build requires,
/// as [`DbConfig::migrations`] directs, and then proves the pseudonymisation
/// boundary holds.
///
/// [`MigrationMode::Apply`] applies the embedded migrations
/// ([`apply_schema`]); [`MigrationMode::Verify`] issues no DDL and only
/// checks ([`verify_schema`]). Preparation runs on the migration DSN
/// ([`DbConfig::migrate_dsn`]); [`verify_domain_isolation`] runs on the
/// runtime pools, since it measures what those credentials can reach, and
/// the migration role holds every domain by design.
///
/// # Errors
///
/// In `apply` mode, whatever [`apply_schema`] returns. In `verify` mode,
/// [`DbError::SchemaNotReady`] when a database does not carry exactly this
/// build's migrations, [`DbError::SchemaUnreadable`] when the migration
/// credential cannot read a set's bookkeeping at all, or [`DbError::Sqlx`]
/// when the check itself cannot run. In both modes, first
/// [`DbError::UnsupportedServer`] when a domain's server is older than
/// [`server_version::MINIMUM`], then
/// [`DbError::SessionNotKept`] when its connections do not keep their session
/// settings, and last whatever
/// [`verify_domain_isolation`] returns.
pub async fn prepare(
    settings: &DbConfig,
    pools: &DomainPools,
    profile: DeploymentProfile,
) -> Result<(), DbError> {
    server_version::verify(pools).await?;
    session_kept::verify(pools).await?;
    match settings.migrations {
        MigrationMode::Apply => apply_schema(settings).await?,
        MigrationMode::Verify => {
            tracing::info!(
                "[database] migrations is `verify`: this server issues no DDL and requires an \
                 already-migrated database"
            );
            verify_schema(settings).await?;
        }
    }
    verify_domain_isolation(pools, &settings.layout(), profile).await
}

/// Verifies, without issuing any DDL, that the database carries exactly the
/// migrations this binary embeds.
///
/// Read-only by construction: it reads each set's `_sqlx_migrations`
/// bookkeeping table and compares versions, success flags and checksums
/// against the embedded sources. That makes it usable both as the boot gate for
/// [`MigrationMode::Verify`] and as an operator check against a running
/// database.
///
/// # Errors
///
/// [`DbError::SchemaNotReady`] naming the first divergence found,
/// [`DbError::SchemaUnreadable`] when this pool's credential cannot read a
/// set's bookkeeping at all, [`DbError::Acquire`] when no connection can be
/// acquired, or [`DbError::Sqlx`] when the bookkeeping read fails for any other
/// reason.
pub async fn verify_migrations(pool: &PgPool) -> Result<(), DbError> {
    let mut conn = acquire(pool).await?;
    verify_recorded_state(&mut conn, &Domain::ALL).await
}

/// Compare the `ext` set and each named domain's set against their embedded
/// sources, on one connection.
///
/// The shared body of [`verify_migrations`] (a pooled connection) and
/// [`verify_schema`] (the one-shot migration connections), so the boot gate and
/// the operator check cannot drift apart.
async fn verify_recorded_state(conn: &mut PgConnection, domains: &[Domain]) -> Result<(), DbError> {
    verify_set(&mut *conn, "ext", &EXT_MIGRATOR).await?;
    for domain in domains {
        let (schema, migrator) = domain_migrator(*domain);
        verify_set(&mut *conn, schema, migrator).await?;
    }
    Ok(())
}

/// Refuses to serve when the database's grants do not hold the domain
/// boundaries the deployment claims.
///
/// Four refusals: a runtime role that can read a pseudonymisation domain it
/// does not own, a runtime role that can write a migration bookkeeping
/// table, two separately configured domains that authenticate as one role,
/// and, under [`DeploymentProfile::Production`], a domain role that does not
/// exist (a sandbox skips it with a warning). The sweep runs in every
/// database a domain pool reaches, since grants are per database, and covers
/// every object kind a read can go through, functions included (PUBLIC holds
/// `EXECUTE` by default, PostgreSQL 18 `GRANT` §Notes). The separation must
/// hold against the database's own roles (GDPR Art. 4(5) and Art. 32(1)(a),
/// <https://eur-lex.europa.eu/eli/reg/2016/679/oj>).
///
/// # Errors
///
/// [`DbError::DomainIsolationBreached`] naming the role, the object kind and
/// the schema-qualified object it can reach, [`DbError::BookkeepingWritable`]
/// naming the role and the bookkeeping table, [`DbError::DomainRoleShared`] when
/// two separately-configured domains authenticate as one role,
/// [`DbError::DomainRoleMissing`] under `production`,
/// [`DbError::PartyDoorBreached`] or [`DbError::ClinicalDoorBreached`] when a
/// door holds more than its functions, [`DbError::DoorMissing`] when a database
/// lacks one of them, or [`DbError::Sqlx`] when a catalog
/// read itself fails.
pub async fn verify_domain_isolation(
    pools: &DomainPools,
    layout: &DomainLayout,
    profile: DeploymentProfile,
) -> Result<(), DbError> {
    let mut databases: Vec<((String, String), &PgPool, Vec<Domain>)> = Vec::new();
    for domain in Domain::ALL {
        let pool = pools.get(domain);
        let database: (String, String) = sqlx::query_as(
            "SELECT system_identifier::text, current_database()::text FROM pg_control_system()",
        )
        .fetch_one(&mut *acquire(pool).await?)
        .await?;
        match databases.iter_mut().find(|(known, ..)| *known == database) {
            Some((.., resident)) => resident.push(domain),
            None => databases.push((database, pool, vec![domain])),
        }
    }
    for (_, pool, resident) in databases {
        verify_role_barriers(pool, profile).await?;
        door::verify_doors(pool, &resident).await?;
        verifier::verify(pool).await?;
    }
    verify_configured_separation(pools, layout).await
}

/// The grant sweep over the database `pool` reaches: every domain role against
/// every schema it must not reach, and against every migration bookkeeping
/// table it must not write.
///
/// Any pool of that database serves: the check reads `pg_catalog` and the
/// `has_*_privilege` functions, which answer about any role from any session.
async fn verify_role_barriers(pool: &PgPool, profile: DeploymentProfile) -> Result<(), DbError> {
    let bookkeeping_schemas: Vec<String> = std::iter::once("ext")
        .chain(Domain::ALL.into_iter().map(Domain::as_str))
        .map(str::to_owned)
        .collect();
    for domain in Domain::ALL {
        let forbidden: Vec<String> = domain
            .barred_from()
            .iter()
            .map(|schema| (*schema).to_owned())
            .collect();
        for role in domain.roles() {
            // The existence probe runs first and separately:
            // `has_table_privilege` raises `undefined_object` for a role that
            // does not exist
            // (<https://www.postgresql.org/docs/18/functions-info.html>), so it
            // can never be evaluated for one, not even under a WHERE that would
            // discard the row.
            let present: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_roles WHERE rolname = $1)")
                    .bind(role)
                    .fetch_one(&mut *acquire(pool).await?)
                    .await?;
            if !present {
                if profile == DeploymentProfile::Production {
                    return Err(DbError::DomainRoleMissing {
                        role: (*role).to_owned(),
                        domain,
                    });
                }
                tracing::warn!(
                    role = *role,
                    %domain,
                    "the domain role does not exist, so this database enforces no grant \
                     separation for that domain; provision the runtime roles (the migrations \
                     create them only with CREATEROLE). deployment.profile = \"production\" \
                     refuses to boot in this state"
                );
                continue;
            }
            // The bookkeeping is what `verify` compares against the embedded
            // sources, so a runtime role able to rewrite it could make an
            // unmigrated or altered database pass.
            let writable: Option<String> = sqlx::query_scalar(
                "SELECT n.nspname || '._sqlx_migrations'
                 FROM pg_namespace n
                 JOIN pg_class c ON c.relnamespace = n.oid AND c.relname = '_sqlx_migrations'
                 WHERE n.nspname = ANY($2)
                   AND has_table_privilege($1, c.oid, 'INSERT,UPDATE,DELETE,TRUNCATE')
                 ORDER BY 1
                 LIMIT 1",
            )
            .bind(role)
            .bind(&bookkeeping_schemas)
            .fetch_optional(&mut *acquire(pool).await?)
            .await?;
            if let Some(relation) = writable {
                return Err(DbError::BookkeepingWritable {
                    role: (*role).to_owned(),
                    relation,
                });
            }
            if forbidden.is_empty() {
                continue;
            }
            let breach: Option<(String, String)> = sqlx::query_as(
                "SELECT kind, relation FROM (
                     SELECT CASE c.relkind
                                WHEN 'S' THEN 'sequence'
                                WHEN 'v' THEN 'view'
                                WHEN 'm' THEN 'materialized view'
                                WHEN 'f' THEN 'foreign table'
                                ELSE 'table'
                            END AS kind,
                            n.nspname || '.' || c.relname AS relation
                     FROM pg_namespace n
                     JOIN pg_class c ON c.relnamespace = n.oid
                     WHERE n.nspname = ANY($2)
                       AND c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S')
                       AND CASE WHEN c.relkind = 'S'
                                THEN has_sequence_privilege($1, c.oid, 'SELECT,USAGE')
                                ELSE has_table_privilege($1, c.oid, 'SELECT')
                           END
                     UNION ALL
                     SELECT 'function', n.nspname || '.' || p.proname
                     FROM pg_namespace n
                     JOIN pg_proc p ON p.pronamespace = n.oid
                     WHERE n.nspname = ANY($2)
                       AND has_function_privilege($1, p.oid, 'EXECUTE')
                 ) reachable
                 ORDER BY relation
                 LIMIT 1",
            )
            .bind(role)
            .bind(&forbidden)
            .fetch_optional(&mut *acquire(pool).await?)
            .await?;
            if let Some((kind, relation)) = breach {
                return Err(DbError::DomainIsolationBreached {
                    role: (*role).to_owned(),
                    kind,
                    relation,
                });
            }
        }
    }
    Ok(())
}

/// The credential check: two domains the operator placed on DIFFERENT DSNs must
/// not authenticate as the same database role.
///
/// `current_user` is read from each pool rather than parsed out of the DSN: a
/// DSN may take its user from the environment, a service file or a `.pgpass`
/// entry, and what matters is the role the session actually holds
/// (<https://www.postgresql.org/docs/18/functions-info.html>).
///
/// Only the three pseudonymisation domains are compared. The audit repository
/// is written by the clinical credential by design, so a deployment that moves
/// it to a database of its own and keeps that role there has made no mistake.
async fn verify_configured_separation(
    pools: &DomainPools,
    layout: &DomainLayout,
) -> Result<(), DbError> {
    let mut roles: Vec<(Domain, String)> = Vec::new();
    for domain in Domain::ALL {
        if !domain.is_pseudonymisation_domain() {
            continue;
        }
        let role: String = sqlx::query_scalar("SELECT current_user::text")
            .fetch_one(&mut *acquire(pools.get(domain)).await?)
            .await?;
        roles.push((domain, role));
    }
    for (index, (domain, role)) in roles.iter().enumerate() {
        for (other, other_role) in roles.iter().skip(index + 1) {
            if role != other_role {
                continue;
            }
            if layout
                .placement(*domain)
                .shares_dsn_with(layout.placement(*other))
            {
                continue;
            }
            return Err(DbError::DomainRoleShared {
                domain: *domain,
                other: *other,
                role: role.clone(),
            });
        }
    }
    Ok(())
}

/// `SQLSTATE` 42501 `insufficient_privilege` — what `PostgreSQL` reports for a
/// refused read, whether the missing grant is on the relation or on its schema
/// (`PostgreSQL` docs § Appendix A "`PostgreSQL` Error Codes", class 42,
/// <https://www.postgresql.org/docs/18/errcodes-appendix.html>).
const SQLSTATE_INSUFFICIENT_PRIVILEGE: &str = "42501";

/// Whether `PostgreSQL` refused this statement for lack of privilege, rather
/// than failing for any other reason.
fn is_insufficient_privilege(error: &sqlx::Error) -> bool {
    matches!(
        error,
        sqlx::Error::Database(refusal)
            if refusal.code().as_deref() == Some(SQLSTATE_INSUFFICIENT_PRIVILEGE)
    )
}

/// The database role this session authenticates as, for an error that must
/// name the credential and not only the schema.
///
/// A failure to read it renders as `unknown`: this runs only while another
/// error is already being reported, and replacing that error with this one
/// would hide the boot failure the operator has to act on.
async fn current_role(conn: &mut PgConnection) -> String {
    sqlx::query_scalar("SELECT current_user::text")
        .fetch_one(&mut *conn)
        .await
        .unwrap_or_else(|_| "unknown".to_owned())
}

/// Classify a failed bookkeeping read: a privilege refusal becomes
/// [`DbError::SchemaUnreadable`], naming the schema and the credential;
/// anything else stays the driver error it was.
///
/// A bare 42501 about `_sqlx_migrations` is unactionable — it names a table an
/// operator has never heard of and no credential at all — and the separated
/// posture reaches it on the very first set.
async fn unreadable_bookkeeping(
    conn: &mut PgConnection,
    schema: &str,
    error: sqlx::Error,
) -> DbError {
    if !is_insufficient_privilege(&error) {
        return DbError::Sqlx(error);
    }
    DbError::SchemaUnreadable {
        schema: schema.to_owned(),
        role: current_role(&mut *conn).await,
        source: error,
    }
}

/// Returns the name of the migration bookkeeping table of `schema`, or `None`
/// when the database holds none.
///
/// `schema` is one of the literals of the migration sets, never input.
///
/// # Errors
/// What [`unreadable_bookkeeping`] makes of a failed read: `to_regclass` answers
/// NULL for a missing relation (PostgreSQL 18 docs, "System Information
/// Functions"), and still raises 42501 for a schema this credential may not enter.
async fn bookkeeping_of(conn: &mut PgConnection, schema: &str) -> Result<Option<String>, DbError> {
    let bookkeeping = format!("{schema}._sqlx_migrations");
    match sqlx::query_scalar::<_, bool>("SELECT to_regclass($1) IS NOT NULL")
        .bind(&bookkeeping)
        .fetch_one(&mut *conn)
        .await
    {
        Ok(present) => Ok(present.then_some(bookkeeping)),
        Err(error) => Err(unreadable_bookkeeping(&mut *conn, schema, error).await),
    }
}

/// Compare one migration set's bookkeeping table against its embedded source.
async fn verify_set(
    conn: &mut PgConnection,
    schema: &str,
    migrator: &Migrator,
) -> Result<(), DbError> {
    let Some(bookkeeping) = bookkeeping_of(&mut *conn, schema).await? else {
        return Err(DbError::SchemaNotReady(SchemaMismatch::NeverMigrated {
            schema: schema.to_owned(),
        }));
    };

    let query = format!("SELECT version, success, checksum FROM {bookkeeping} ORDER BY version");
    let applied: Vec<(i64, bool, Vec<u8>)> = match sqlx::query_as(sqlx::AssertSqlSafe(query))
        .fetch_all(&mut *conn)
        .await
    {
        Ok(applied) => applied,
        Err(error) => return Err(unreadable_bookkeeping(&mut *conn, schema, error).await),
    };

    let mut unknown: Vec<i64> = applied.iter().map(|(version, _, _)| *version).collect();
    let mut missing: Vec<i64> = Vec::new();
    for embedded in migrator.iter() {
        let Some((version, success, checksum)) = applied
            .iter()
            .find(|(version, _, _)| *version == embedded.version)
        else {
            missing.push(embedded.version);
            continue;
        };
        unknown.retain(|known| known != version);
        if !success {
            return Err(DbError::SchemaNotReady(SchemaMismatch::Failed {
                schema: schema.to_owned(),
                version: *version,
            }));
        }
        if checksum.as_slice() != embedded.checksum.as_ref() {
            return Err(DbError::SchemaNotReady(SchemaMismatch::ChecksumMismatch {
                schema: schema.to_owned(),
                version: *version,
            }));
        }
    }
    if !missing.is_empty() {
        return Err(DbError::SchemaNotReady(SchemaMismatch::Missing {
            schema: schema.to_owned(),
            versions: missing,
        }));
    }
    if !unknown.is_empty() {
        return Err(DbError::SchemaNotReady(SchemaMismatch::Ahead {
            schema: schema.to_owned(),
            versions: unknown,
        }));
    }
    Ok(())
}

/// Asks for the session advisory lock the whole preparation of one database
/// holds.
///
/// It is asked for again and again and never waited for: a statement that waits
/// holds a snapshot, a concurrent index build waits for every older snapshot, and
/// the two replicas would stand in a deadlock (PostgreSQL 18, "Building Indexes
/// Concurrently").
const PREPARATION_LOCK: &str =
    "SELECT pg_try_advisory_lock(hashtext('ferroehr:schema-preparation'))";

/// Runs the bootstrap, the `ext` set and each named set on one dedicated
/// connection.
///
/// `ext` runs first, so every later set finds its roles, helpers and posture
/// table, and an applied set is a no-op. A schema a set only names
/// ([`Domain::names_schemas_of`]) that this run created is dropped again with
/// `RESTRICT` (<https://www.postgresql.org/docs/18/sql-dropschema.html>), so
/// one that came to hold anything stays and the failure is reported.
///
/// The whole sequence holds one session advisory lock
/// (<https://www.postgresql.org/docs/18/explicit-locking.html#ADVISORY-LOCKS>),
/// so replicas that boot together prepare one at a time and the later ones
/// find every set applied. The lock ends with the session, and both callers
/// close the connection afterwards, so an early return releases it too.
async fn apply_migrations(
    conn: &mut PgConnection,
    options: &PgConnectOptions,
    domains: &[Domain],
) -> Result<(), DbError> {
    // A migration that builds a unique key over stored values is refused with those values.
    sqlx::query(session::CLIENT_CHECK_AND_TERSE_LOG)
        .execute(&mut *conn)
        .await?;
    // NOTE: our own design (#6744): two sessions running `CREATE SCHEMA IF NOT EXISTS`
    // at once collide on `pg_namespace_nspname_index`, before sqlx's own migration lock.
    while !sqlx::query_scalar::<_, bool>(PREPARATION_LOCK)
        .fetch_one(&mut *conn)
        .await?
    {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    if server_version::FindOrStore::of(conn) == server_version::FindOrStore::InsertThenRead {
        // NOTE: PostgreSQL 18 docs, check_function_bodies: audit 0001 and 0011 write PL/pgSQL
        // bodies with ON CONFLICT DO SELECT, which 18 cannot parse; audit 0012 replaces them.
        sqlx::query("SET check_function_bodies = off")
            .execute(&mut *conn)
            .await?;
    }
    retired::guard(&mut *conn).await?;
    let named_only: Vec<&'static str> = bootstrap_schemas(domains)
        .into_iter()
        .filter(|domain| !domains.contains(domain))
        .map(Domain::as_str)
        .collect();
    let preexisting = present_schemas(&mut *conn, &named_only).await?;
    for statement in bootstrap_statements(domains) {
        // Each statement is built from the `Domain::as_str` literals, never
        // input; DDL takes no bind placeholder.
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *conn)
            .await?;
    }

    sqlx::query("SET search_path TO ext")
        .execute(&mut *conn)
        .await?;
    let waits = LockWaits::default();
    lock_wait::run_set(&mut *conn, options, "ext", &EXT_MIGRATOR, waits).await?;

    for domain in domains {
        let (schema, migrator) = domain_migrator(*domain);
        // The schema name is one of the literals in `domain_migrator`, never
        // input; PostgreSQL's SET takes no bind placeholder.
        let search_path = format!("SET search_path TO {schema}, ext");
        sqlx::query(sqlx::AssertSqlSafe(search_path))
            .execute(&mut *conn)
            .await?;
        lock_wait::run_set(&mut *conn, options, schema, migrator, waits).await?;
        if *domain == Domain::Party {
            // NOTE: our own design (#6851), the party store holds its fence key before any party
            // commit raises a fence through the clinical door.
            crate::party_binding::fence::draw_key(&mut *conn)
                .await
                .map_err(DbError::FenceKey)?;
        }
    }
    verifier::grant(&mut *conn, domains).await?;
    // A store's partitioned parents get their first statistics here, where the
    // migration credential that owns them holds the connection (#4453).
    let stores: Vec<&str> = parent_statistics::STORES
        .into_iter()
        .filter(|store| domains.contains(store))
        .map(Domain::as_str)
        .collect();
    parent_statistics::refresh(&mut *conn, &stores, parent_statistics::Reach::Behind).await?;
    for schema in named_only {
        if preexisting.contains(&schema) {
            continue;
        }
        // The name is a `Domain::as_str` literal, never input.
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema}")))
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

// ── Erasure ──────────────────────────────────────────────────────────────────

/// One database an erasure reaches, and the schemas of this build in it.
///
/// No openEHR spec governs this — our own design.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DatabaseErasure {
    /// The database's name, as the server reports it (`current_database()`).
    pub database: String,
    /// The domains resident in this database.
    pub domains: Vec<Domain>,
    /// The schemas of this build present in it: before an erasure, the ones it
    /// would drop; after one, the ones it dropped.
    pub schemas: Vec<&'static str>,
}

/// Every database the domains reach, with the schemas of this build each one
/// holds, and the stored instance id.
///
/// No openEHR spec governs this — our own design.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EraseReport {
    /// One entry per database, in preparation order.
    pub databases: Vec<DatabaseErasure>,
    /// The instance id the clinical schema stores, if it stores one.
    pub instance_id: Option<uuid::Uuid>,
}

impl EraseReport {
    /// Adds what one database, in which `domains` live, answered: its name, its
    /// schemas of this build, and the instance id if it stores one.
    fn add(
        &mut self,
        domains: Vec<Domain>,
        (database, schemas, instance_id): (String, Vec<&'static str>, Option<uuid::Uuid>),
    ) {
        self.instance_id = self.instance_id.or(instance_id);
        self.databases.push(DatabaseErasure {
            database,
            domains,
            schemas,
        });
    }

    /// Whether no database holds a schema of this build.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.databases.iter().all(|db| db.schemas.is_empty())
    }

    /// The name of the database the clinical domain lives in.
    #[must_use]
    pub fn clinical_database(&self) -> Option<&str> {
        self.databases
            .iter()
            .find(|db| db.domains.contains(&Domain::Clinical))
            .map(|db| db.database.as_str())
    }
}

/// Returns the schemas this build creates in a database where the sets of
/// `domains` are applied, in the order an erasure drops them: the sets' own,
/// each door before its set's schema (`party_door` before `party`,
/// `clinical_door` before `clinical`, #6320), then `ext`.
///
/// The names are the [`domain_migrator`] literals, the doors and `ext`, never
/// input.
fn owned_schemas(domains: &[Domain]) -> Vec<&'static str> {
    let mut schemas: Vec<&'static str> = Vec::new();
    for domain in domains.iter().rev() {
        match *domain {
            Domain::Party => schemas.push(door::PARTY_DOOR),
            Domain::Clinical => schemas.push(door::CLINICAL_DOOR),
            Domain::Audit => {}
        }
        schemas.push(domain_migrator(*domain).0);
    }
    schemas.push("ext");
    schemas
}

/// Returns the schemas an erasure drops in the connected database, where the
/// sets of `domains` are applied: those of [`owned_schemas`] that exist, and
/// any other schema name of this build that exists and holds nothing.
///
/// The PostgreSQL image of a release creates `clinical` and `audit` in the
/// database it prepares, so a database may carry the schema of a domain kept
/// elsewhere, empty; an erasure removes it too, and never one that holds an
/// object.
async fn erasable_schemas(
    conn: &mut PgConnection,
    domains: &[Domain],
) -> Result<Vec<&'static str>, DbError> {
    let mut schemas = present_schemas(&mut *conn, &owned_schemas(domains)).await?;
    let others: Vec<&'static str> = Domain::ALL
        .into_iter()
        .filter(|domain| !domains.contains(domain))
        .map(Domain::as_str)
        .collect();
    let names: Vec<String> = others.iter().map(|s| (*s).to_owned()).collect();
    let empty: Vec<String> = sqlx::query_scalar(
        "SELECT n.nspname::text FROM pg_namespace n WHERE n.nspname = ANY($1) \
         AND NOT EXISTS (SELECT 1 FROM pg_class c WHERE c.relnamespace = n.oid) \
         AND NOT EXISTS (SELECT 1 FROM pg_proc p WHERE p.pronamespace = n.oid) \
         AND NOT EXISTS (SELECT 1 FROM pg_type t WHERE t.typnamespace = n.oid)",
    )
    .bind(&names)
    .fetch_all(&mut *conn)
    .await?;
    schemas.extend(
        others
            .into_iter()
            .filter(|schema| empty.iter().any(|name| name == schema)),
    );
    Ok(schemas)
}

/// The schemas among `candidates` that exist in the connected database, in the
/// order given.
async fn present_schemas(
    conn: &mut PgConnection,
    candidates: &[&'static str],
) -> Result<Vec<&'static str>, DbError> {
    let names: Vec<String> = candidates.iter().map(|s| (*s).to_owned()).collect();
    let present: Vec<String> =
        sqlx::query_scalar("SELECT nspname::text FROM pg_namespace WHERE nspname = ANY($1)")
            .bind(&names)
            .fetch_all(&mut *conn)
            .await?;
    Ok(candidates
        .iter()
        .copied()
        .filter(|schema| present.iter().any(|name| name == schema))
        .collect())
}

/// The instance id `clinical.usage_report_instance` stores, when the relation
/// exists and holds its row.
async fn stored_instance_id(conn: &mut PgConnection) -> Result<Option<uuid::Uuid>, DbError> {
    let present: bool =
        sqlx::query_scalar("SELECT to_regclass('clinical.usage_report_instance') IS NOT NULL")
            .fetch_one(&mut *conn)
            .await?;
    if !present {
        return Ok(None);
    }
    let id = sqlx::query_scalar("SELECT instance_id FROM clinical.usage_report_instance")
        .fetch_optional(&mut *conn)
        .await?;
    Ok(id)
}

/// Reports what [`erase_schema`] would drop, issuing no DDL and writing
/// nothing.
///
/// It connects as [`apply_schema`] does, one credential per database, and
/// lists the schemas of every set `apply` runs there.
/// No openEHR spec governs this — our own design.
///
/// # Errors
///
/// [`DbError::DomainMigratorElsewhere`] when a domain's migration credential
/// and its runtime DSN reach different databases, and [`DbError::Sqlx`] when a
/// connection or a catalog read fails.
pub async fn erase_inventory(settings: &DbConfig) -> Result<EraseReport, DbError> {
    let mut report = EraseReport::default();
    for group in preparation_plan(settings).await? {
        let mut conn = migration_connection(&group.dsn).await?;
        let outcome = async {
            let database: String = sqlx::query_scalar("SELECT current_database()::text")
                .fetch_one(&mut conn)
                .await?;
            let schemas = erasable_schemas(&mut conn, &group.domains).await?;
            let instance_id = if group.domains.contains(&Domain::Clinical) {
                stored_instance_id(&mut conn).await?
            } else {
                None
            };
            Ok::<_, DbError>((database, schemas, instance_id))
        }
        .await;
        close_quietly(conn).await;
        report.add(group.domains, outcome?);
    }
    Ok(report)
}

/// Drops every schema this build creates, in every database the domains
/// reach, with every row they hold and the stored instance id.
///
/// Per database, once no other session is connected, one transaction drops
/// `ext` and each resident domain's schema `CASCADE`
/// (<https://www.postgresql.org/docs/18/sql-dropschema.html>), and an empty
/// schema of another domain; the roles and the database stay. A
/// schema already absent is skipped. The report lists the schemas dropped per
/// database and the instance id stored before. No openEHR spec governs this:
/// our own design, for the removal `docs/law/eu/cra/text.html` Annex I Part
/// I(2)(m) asks for.
///
/// # Errors
///
/// [`DbError::SessionsConnected`] when another session stays connected to a
/// database, [`DbError::DomainMigratorElsewhere`] when a domain's migration
/// credential and its runtime DSN reach different databases, and
/// [`DbError::Sqlx`] when a connection fails, the credential does not own a
/// schema, or a lock is not granted within 30 seconds. A database already
/// erased stays erased; the failing one is rolled back.
pub async fn erase_schema(settings: &DbConfig) -> Result<EraseReport, DbError> {
    let mut report = EraseReport::default();
    for group in preparation_plan(settings).await? {
        let mut conn = migration_connection(&group.dsn).await?;
        let outcome = drop_owned_schemas(&mut conn, &group.domains).await;
        close_quietly(conn).await;
        report.add(group.domains, outcome?);
    }
    Ok(report)
}

/// Drops one database's schemas in one transaction, given the sets applied
/// there, and returns its name, the schemas dropped and the instance id it
/// stored.
async fn drop_owned_schemas(
    conn: &mut PgConnection,
    domains: &[Domain],
) -> Result<(String, Vec<&'static str>, Option<uuid::Uuid>), DbError> {
    let database: String = sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(&mut *conn)
        .await?;
    erase_fence::await_alone(&mut *conn, &database).await?;
    let mut tx = conn.begin().await?;
    // A session that connects after the check holds locks on what it reads;
    // the drop fails after 30 s instead of waiting behind it
    // (<https://www.postgresql.org/docs/18/runtime-config-client.html>).
    sqlx::query("SET LOCAL lock_timeout = '30s'")
        .execute(&mut *tx)
        .await?;
    let instance_id = if domains.contains(&Domain::Clinical) {
        stored_instance_id(&mut tx).await?
    } else {
        None
    };
    let schemas = erasable_schemas(&mut tx, domains).await?;
    for schema in &schemas {
        // The name is one of the `owned_schemas` literals, never input;
        // DROP SCHEMA takes no bind placeholder.
        let statement = format!("DROP SCHEMA IF EXISTS {schema} CASCADE");
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *tx)
            .await?;
    }
    // NOTE: our own design (#5762), a schema reset outside any request.
    tx.commit().await?;
    Ok((database, schemas, instance_id))
}

// ── Deployment posture ───────────────────────────────────────────────────────

/// The cluster a pool reaches, as `pg_control_system().system_identifier`.
///
/// Read from the control file rather than compared as DSN text: two DSNs can
/// reach one cluster through different host names, a proxy or a pooler, and a
/// string comparison would pass a deployment that is not separated (#3226).
///
/// # Errors
/// [`DbError::Sqlx`] when the read fails; a credential the deployment barred
/// from the function is reported, never read as a distinct cluster.
pub async fn cluster_identity(pool: &PgPool) -> Result<String, DbError> {
    let id: String = sqlx::query_scalar("SELECT system_identifier::text FROM pg_control_system()")
        .fetch_one(&mut *acquire(pool).await?)
        .await?;
    Ok(id)
}

/// Returns the domains whose database schema preparation reaches on a
/// credential that also serves requests.
///
/// The migration DSN names ONE database, so a domain living in another one is
/// prepared on that database's `[database.<domain>] migrate_url` credential when the
/// deployment names one, and on the domain's own runtime DSN otherwise. The
/// answer comes from the preparation plan itself (the same private plan
/// [`prepare`] runs), which resolves database identity rather than DSN text, so
/// a second credential on the migrator's own database is correctly not
/// counted.
///
/// Empty under [`MigrationMode::Verify`], which issues no DDL at all, and empty
/// when every database is prepared on a migration credential.
///
/// No openEHR spec governs deployment posture — our own design/extension.
///
/// # Errors
/// [`DbError::Sqlx`] when a migration connection cannot be opened or its
/// database identity cannot be read, and [`DbError::DomainMigratorElsewhere`]
/// when a domain's migration credential and its runtime DSN reach different
/// databases.
pub async fn domains_prepared_on_a_runtime_credential(
    settings: &DbConfig,
) -> Result<Vec<Domain>, DbError> {
    if settings.migrations != MigrationMode::Apply {
        return Ok(Vec::new());
    }
    let mut on_runtime: Vec<Domain> = preparation_plan(settings)
        .await?
        .into_iter()
        .filter(|group| group.credential == PreparationCredential::Runtime)
        .flat_map(|group| group.domains)
        .collect();
    on_runtime.sort_unstable();
    Ok(on_runtime)
}

/// Stamp whether the database guards hold every stored subject reference to
/// an opaque UUID (#3241).
///
/// `required` once the deployment declares its pseudonym namespaces, `open`
/// otherwise. Written by the clinical runtime role on every boot through the
/// `SECURITY DEFINER` writer, and read by the `ehr_subject_pseudonym_guard`
/// trigger — the runtime role holds no privilege on the posture table itself,
/// so it cannot relax a guard by writing its own posture row.
///
/// # Errors
/// [`DbError::Sqlx`] when the write fails.
pub async fn stamp_subject_posture(pool: &PgPool, required: bool) -> Result<(), DbError> {
    let value = if required { "required" } else { "open" };
    sqlx::query("SELECT ext.stamp_posture('subject_pseudonyms', $1)")
        .bind(value)
        .execute(&mut *acquire(pool).await?)
        .await?;
    Ok(())
}

/// How many EHRs hold a subject reference that is not a UUID.
///
/// The rows a newly declared pseudonym namespace finds already stored, which
/// the guard cannot refuse after the fact and boot reports instead of
/// skipping (#3241).
///
/// # Errors
/// [`DbError::Sqlx`] when the count fails.
pub async fn non_pseudonym_subjects(pool: &PgPool) -> Result<i64, DbError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ehr WHERE subject_id IS NOT NULL \
         AND subject_id !~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'",
    )
    .fetch_one(&mut *acquire(pool).await?)
    .await?;
    Ok(count)
}

#[cfg(test)]
mod tests;
