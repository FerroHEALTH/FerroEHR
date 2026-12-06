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
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use crate::db::DbConfig;
use crate::db::domain::{Domain, DomainDsn};

/// A database URL to a host on the network whose `sslmode` does not verify
/// the server, refused by the `production` profile.
///
/// `docs/law/eu/cra/text.html Annex I Part I(2)(e)` asks for the
/// confidentiality of data in transit. The source is the family's transport
/// rule, which names the key, the mode and `verify-full`; this error adds
/// only FerroEHR's profile and how the gap is accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "deployment.profile = \"production\" refuses the database transport; unverified_database \
     accepted by name in deployment_accepts runs with it"
)]
pub struct UnverifiedDatabase {
    /// The configuration key of the URL.
    key: &'static str,
    /// The `sslmode` the URL names, `None` when it names none.
    mode: Option<SslMode>,
    /// The refusal of the shared rule, over the same key and mode.
    #[source]
    source: TransportError,
}

impl UnverifiedDatabase {
    /// The configuration key of the URL, such as `database.party.url`.
    #[must_use]
    pub const fn key(&self) -> &'static str {
        self.key
    }

    /// The `sslmode` the URL names, `None` when it names none.
    #[must_use]
    pub const fn mode(&self) -> Option<SslMode> {
        self.mode
    }

    /// The refusal of the shared rule this finding carries as its source.
    #[must_use]
    pub const fn refusal(&self) -> &TransportError {
        &self.source
    }
}

// NOTE: no specification governs this: our own design; the posture document names the key and the
// mode, `null` when the URL names none, as the shared error holds them.
impl Serialize for UnverifiedDatabase {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut finding = serializer.serialize_struct("UnverifiedDatabase", 2)?;
        finding.serialize_field("key", self.key)?;
        finding.serialize_field("mode", &self.mode.map(SslMode::as_str))?;
        finding.end()
    }
}

/// Judges the URL at `key`: the finding, or `None` when it verifies the server.
///
/// The rule is `ferrohealth_config::libpq::judge_transport` under its
/// production profile, so a URL that reaches no network passes too.
#[must_use]
pub fn transport(key: &'static str, url: &SecretUrl) -> Option<UnverifiedDatabase> {
    match judge_transport(key, url, Profile::Production, false) {
        Err(source @ TransportError::Unverified { mode, .. }) => {
            Some(UnverifiedDatabase { key, mode, source })
        }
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
