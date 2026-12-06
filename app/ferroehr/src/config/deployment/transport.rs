// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether each database URL verifies the server it reaches (#7115).
//!
//! The rule is the FerroHEALTH family's: a URL to a host on the network
//! verifies the server's certificate and host name (`sslmode=verify-full`);
//! a loopback host or a Unix socket crosses no network and passes whatever
//! it names. [`transport`] judges one URL, so the check can move to a shared
//! implementation with no change of behaviour.

use std::net::IpAddr;
use std::str::FromStr;

use ferrohealth_secret::secret_url::SecretUrl;
use serde::Serialize;
use sqlx::postgres::{PgConnectOptions, PgSslMode};

use crate::db::DbConfig;
use crate::db::domain::{Domain, DomainDsn};

/// A database URL to a host on the network whose `sslmode` does not verify
/// the server.
///
/// `docs/law/eu/cra/text.html Annex I Part I(2)(e)` asks for the
/// confidentiality of data in transit; only `verify-full` checks the chain and
/// the host name (PostgreSQL 19 documentation, section 32.19.1 and Table
/// 32.4), so `require` encrypts to whoever answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, thiserror::Error)]
#[error(
    "{key} names sslmode={mode}, which does not verify the server's certificate and host name \
     (PostgreSQL 19 documentation, section 32.19.1); deployment.profile = \"production\" asks \
     for sslmode=verify-full with sslrootcert, a loopback host or a Unix socket, or \
     unverified_database accepted by name in deployment_accepts"
)]
pub struct UnverifiedDatabase {
    /// The configuration key of the URL, such as `database.party.url`.
    pub key: &'static str,
    /// The `sslmode` the URL names, `prefer` when it names none.
    pub mode: &'static str,
}

/// Judges the URL at `key`: `None` when it verifies the server or reaches no
/// network, the finding otherwise.
#[must_use]
pub fn transport(key: &'static str, url: &str) -> Option<UnverifiedDatabase> {
    // NOTE: our own design: an unreadable URL is absent here, as the pool refuses it at boot under
    // its own error, so no gap is inferred from it.
    let options = PgConnectOptions::from_str(url).ok()?;
    // NOTE: PostgreSQL 19 documentation, section 32.19.1 and Table 32.4: only verify-full checks the
    // chain and the host name; a loopback host or a Unix socket crosses no network to intercept.
    let mode = match options.get_ssl_mode() {
        PgSslMode::VerifyFull => return None,
        _ if is_local(&options) => return None,
        PgSslMode::Disable => "disable",
        PgSslMode::Allow => "allow",
        PgSslMode::Prefer => "prefer",
        PgSslMode::Require => "require",
        PgSslMode::VerifyCa => "verify-ca",
    };
    Some(UnverifiedDatabase { key, mode })
}

/// Every database URL `database` names, judged, in key order.
#[must_use]
pub fn unverified_databases(database: &DbConfig) -> Vec<UnverifiedDatabase> {
    let mut urls: Vec<(&'static str, Option<&SecretUrl>)> = vec![
        ("database.url", Some(&database.url)),
        ("database.migrate_url", database.migrate_url.as_ref()),
        ("database.listen_url", database.listen_url.as_ref()),
    ];
    for domain in [Domain::Clinical, Domain::Party, Domain::Audit] {
        let [url, migrate, listen] = domain_keys(domain);
        let dsn: &DomainDsn = database.domain(domain);
        urls.push((url, dsn.url.as_ref()));
        urls.push((migrate, dsn.migrate_url.as_ref()));
        urls.push((listen, dsn.listen_url.as_ref()));
    }
    urls.into_iter()
        .filter_map(|(key, url)| transport(key, url?.expose()))
        .collect()
}

/// The keys of one domain's `url`, `migrate_url` and `listen_url`.
const fn domain_keys(domain: Domain) -> [&'static str; 3] {
    match domain {
        Domain::Clinical => [
            "database.clinical.url",
            "database.clinical.migrate_url",
            "database.clinical.listen_url",
        ],
        Domain::Party => [
            "database.party.url",
            "database.party.migrate_url",
            "database.party.listen_url",
        ],
        Domain::Audit => [
            "database.audit.url",
            "database.audit.migrate_url",
            "database.audit.listen_url",
        ],
    }
}

/// Whether `options` reach PostgreSQL over a Unix socket or a loopback host.
fn is_local(options: &PgConnectOptions) -> bool {
    let host = options.get_host();
    options.get_socket().is_some()
        || host.starts_with('/')
        || host == "localhost"
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}
