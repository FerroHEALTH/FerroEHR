// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether each database URL verifies the server it reaches (#7115).
//!
//! The rule is the FerroHEALTH family's: a URL to a host on the network
//! verifies the server's certificate and host name (`sslmode=verify-full`);
//! a loopback host or a Unix socket crosses no network and passes whatever
//! it names. [`transport`] judges one URL by the shared implementation in
//! `ferrohealth-config`.

use ferrohealth_config::libpq::{Profile, SslMode, TransportError, judge_transport};
use ferrohealth_secret::secret_url::SecretUrl;
use serde::Serialize;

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

/// Judges the URL at `key`: the finding, or `None` when it verifies the server.
///
/// The rule is `ferrohealth_config::libpq::judge_transport` under its
/// production profile, so a URL that reaches no network passes too.
#[must_use]
pub fn transport(key: &'static str, url: &SecretUrl) -> Option<UnverifiedDatabase> {
    match judge_transport(key, url, Profile::Production, false) {
        Err(TransportError::Unverified { mode, .. }) => Some(UnverifiedDatabase {
            key,
            mode: mode.map_or("prefer", SslMode::as_str),
        }),
        // NOTE: our own design: an unreadable URL is absent here, as the pool refuses it at boot under
        // its own error, so no gap is inferred from it.
        Ok(_) | Err(_) => None,
    }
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
        .filter_map(|(key, url)| transport(key, url?))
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
