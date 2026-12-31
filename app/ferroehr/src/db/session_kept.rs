// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The start check that a connection keeps what its session sets.
//!
//! Every pooled connection sets its domain's `search_path` and its statement
//! timeout once, when it opens (`db::session`), and a schema preparation
//! sets the path of each migration set and holds a session lock, so each server
//! connection has to belong to one client for the whole session. PostgreSQL
//! itself, a proxy that keeps sessions and a pooler in session mode do that. No
//! openEHR spec governs this: our own design.

use std::time::Duration;

use sqlx::postgres::PgConnectOptions;
use sqlx::{Connection as _, PgConnection, Row as _};

use super::domain::Domain;
use super::{
    DbConfig, DbError, PreparationCredential, PreparationGroup, close_quietly, preparation_plan,
};

/// The most clients held at once for one address.
///
/// Two clients of one pooler process always meet, so this many see a pooler
/// that runs as up to five processes behind one address.
const CLIENTS: u32 = 6;

/// The fewest clients that say anything: one alone always reads its own mark.
const FEWEST: usize = 2;

/// How long a client past [`FEWEST`] may take, before the check goes on with
/// the clients it holds: a pooler in session mode with few server connections
/// lets it wait.
const FURTHER: Duration = Duration::from_secs(2);

/// How often every session reads its own setting back.
const LOOKS: usize = 2;

/// Why a database address cannot serve.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// Its connections do not keep what their session sets, which every
    /// statement reads its schema and its time limit from.
    #[error(
        "the connections of `{key}` do not keep their session settings, which FerroEHR needs: \
         connect to PostgreSQL directly or through a pooler in session mode (PgBouncer: \
         `pool_mode = session`) \
         (https://ferroehr.eu/docs/latest/installation/several-instances.html)"
    )]
    NotKept {
        /// The configuration key of the address.
        key: String,
    },
    /// It did not answer two clients at once in time.
    #[error(
        "`{key}` did not answer two connections at once within {limit:?}: check that PostgreSQL is \
         reached there, and that a pooler between has at least `[database] connection_budget` \
         server connections for each instance \
         (https://ferroehr.eu/docs/latest/installation/several-instances.html)"
    )]
    Unanswered {
        /// The configuration key of the address.
        key: String,
        /// How long the check waited for one connection.
        limit: Duration,
    },
}

/// One address to check, and the configuration key it stands under.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Address<'a> {
    /// The DSN. Never rendered: it carries a credential.
    dsn: &'a str,
    /// Its configuration key.
    key: String,
}

/// The addresses the domain pools connect on.
fn serving(settings: &DbConfig) -> impl Iterator<Item = Address<'_>> {
    Domain::ALL.into_iter().map(|domain| Address {
        dsn: settings.dsn(domain),
        key: if settings.is_separated(domain) {
            format!("[database.{domain}] url")
        } else {
            "[database] url".to_owned()
        },
    })
}

/// The addresses the schema of each database is prepared on.
pub(super) fn preparing<'a>(
    settings: &'a DbConfig,
    plan: &'a [PreparationGroup],
) -> impl Iterator<Item = Address<'a>> {
    plan.iter().map(|group| {
        let named = |dsn: fn(&DbConfig, Domain) -> Option<&str>, setting: &str| {
            Domain::ALL
                .into_iter()
                .find(|domain| dsn(settings, *domain) == Some(group.dsn.as_str()))
                .map_or_else(
                    || format!("[database] {setting}"),
                    |domain| format!("[database.{domain}] {setting}"),
                )
        };
        Address {
            dsn: &group.dsn,
            key: match group.credential {
                PreparationCredential::Migrator if settings.migrator_is_separated() => {
                    "[database] migrate_url".to_owned()
                }
                PreparationCredential::Migrator => "[database] url".to_owned(),
                PreparationCredential::DomainMigrator => {
                    named(DbConfig::domain_migrate_dsn, "migrate_url")
                }
                PreparationCredential::Runtime => {
                    named(|settings, domain| Some(settings.dsn(domain)), "url")
                }
            },
        }
    })
}

/// A client's session, which sets a mark and reads the mark in force.
trait Session {
    /// Sets `mark` for the rest of the session.
    async fn mark(&mut self, mark: &str) -> Result<(), sqlx::Error>;
    /// The mark the next statement of the session runs under.
    async fn marked(&mut self) -> Result<Option<String>, sqlx::Error>;
}

// NOTE: PostgreSQL docs, "Message Flow", "Simple Query": one exchange a statement, so the check
// needs no prepared statement kept beside the setting it asks about.
impl Session for PgConnection {
    async fn mark(&mut self, mark: &str) -> Result<(), sqlx::Error> {
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "SET ferroehr.session = '{mark}'"
        )))
        .execute(self)
        .await?;
        Ok(())
    }

    async fn marked(&mut self) -> Result<Option<String>, sqlx::Error> {
        sqlx::raw_sql("SELECT current_setting('ferroehr.session', true)")
            .fetch_one(self)
            .await?
            .try_get(0)
    }
}

/// Whether all of `sessions`, each with a mark of its own, read their own back
/// every time.
///
/// A session that keeps its settings always does. Where statements of two
/// clients share server connections, the two marks meet on one connection or a
/// look lands on a connection without the mark. Every mark is set before the
/// first look, so two clients of one process meet whichever they are.
async fn kept(sessions: &mut [impl Session]) -> Result<bool, sqlx::Error> {
    let mut marked = Vec::with_capacity(sessions.len());
    for session in sessions {
        let mark = uuid::Uuid::now_v7().simple().to_string();
        session.mark(&mark).await?;
        marked.push((session, mark));
    }
    for _ in 0..LOOKS {
        for (session, mark) in &mut marked {
            // Twice in a row, so connections handed out in turn show too.
            for _ in 0..2 {
                if session.marked().await?.as_ref() != Some(mark) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// Opens one client and runs its first statement, which a pooler that has no
/// server connection left makes wait.
async fn client(options: &PgConnectOptions) -> Result<PgConnection, sqlx::Error> {
    let mut conn = PgConnection::connect_with(options).await?;
    conn.mark("open").await?;
    Ok(conn)
}

/// Opens up to `most` clients of `address`, and at least [`FEWEST`].
///
/// A client past [`FEWEST`] that is not admitted ends the opening and no more:
/// a server with few connections left is checked with those it gives.
async fn clients(
    address: &Address<'_>,
    most: usize,
    limit: Duration,
) -> Result<Vec<PgConnection>, DbError> {
    let options: PgConnectOptions = address.dsn.parse()?;
    let mut held = Vec::with_capacity(most);
    while held.len() < most {
        let needed = held.len() < FEWEST;
        let wait = if needed { limit } else { limit.min(FURTHER) };
        match tokio::time::timeout(wait, client(&options)).await {
            Ok(Ok(conn)) => held.push(conn),
            Ok(Err(error)) if needed => return Err(error.into()),
            Err(_) if needed => {
                return Err(SessionError::Unanswered {
                    key: address.key.clone(),
                    limit,
                }
                .into());
            }
            Ok(Err(_)) | Err(_) => {
                tracing::warn!(
                    key = address.key,
                    clients = held.len(),
                    "the check of the session settings is weaker: it was given fewer connections \
                     than it asked for, so a pooler of several processes may not be seen"
                );
                break;
            }
        }
    }
    Ok(held)
}

/// Refuses `settings` when the connections of one of its addresses, serving or
/// preparing, do not keep their session settings. Writes nothing.
///
/// # Errors
///
/// [`DbError::Session`] naming the configuration key,
/// [`DbError::DomainMigratorElsewhere`] when a domain's migration credential
/// and its runtime DSN reach different databases, and [`DbError::Sqlx`] when a
/// DSN does not parse, a connection or a statement fails.
pub async fn check(settings: &DbConfig) -> Result<(), DbError> {
    let plan = preparation_plan(settings).await?;
    verify_planned(settings, &plan).await
}

/// [`check`] for a caller that made the plan of the preparation.
pub(super) async fn verify_planned(
    settings: &DbConfig,
    plan: &[PreparationGroup],
) -> Result<(), DbError> {
    let addresses = serving(settings).chain(preparing(settings, plan));
    verify(settings, addresses).await
}

/// Refuses the first of `addresses` whose connections do not keep their session
/// settings; an address that comes twice is checked once.
///
/// The clients of one address are held at once, as many as [`CLIENTS`] and a
/// pool of `settings` allow, and closed before the next address.
///
/// # Errors
///
/// [`DbError::Session`] naming the configuration key, and [`DbError::Sqlx`]
/// when a DSN does not parse, a connection or a statement fails.
pub(super) async fn verify<'a>(
    settings: &DbConfig,
    addresses: impl Iterator<Item = Address<'a>>,
) -> Result<(), DbError> {
    let limit = settings.acquire_timeout.get();
    let most = usize::try_from(settings.pool_size().min(CLIENTS))
        .unwrap_or(FEWEST)
        .max(FEWEST);
    let mut checked: Vec<&str> = Vec::new();
    for address in addresses {
        if checked.contains(&address.dsn) {
            continue;
        }
        checked.push(address.dsn);
        tracing::info!(
            key = address.key,
            "checking that its connections keep their session settings"
        );
        let mut held = clients(&address, most, limit).await?;
        let Ok(kept) = tokio::time::timeout(limit, kept(&mut held)).await else {
            return Err(SessionError::Unanswered {
                key: address.key,
                limit,
            }
            .into());
        };
        for conn in held {
            close_quietly(conn).await;
        }
        if !kept? {
            return Err(SessionError::NotKept { key: address.key }.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
