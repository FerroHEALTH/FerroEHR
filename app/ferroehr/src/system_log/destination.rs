// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where each configured sink delivers, read once from the configuration as
//! the sinks start, for the operator's view (#7882): the repository's host and
//! port, and when the client certificate the sink presents expires. No
//! specification governs the report: our own design.

use std::collections::BTreeMap;

use ferrohealth_config::tls::TlsClientSection;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject as _;
use x509_cert::der::Decode as _;

use crate::system_log::AuditError;
use crate::system_log::config::AuditConfig;
use crate::system_log::store::delivery::Sink;
use crate::system_log::store::delivery::status::Destination;

/// The destination of each sink `config` names.
///
/// # Errors
/// [`AuditError::Transport`] when an address names no host or port, or a
/// client identity cannot be read or carries no certificate.
pub(super) fn destinations(
    config: &AuditConfig,
) -> Result<BTreeMap<Sink, Destination>, AuditError> {
    let mut found = BTreeMap::new();
    if let Some(syslog) = &config.syslog {
        let address = syslog
            .address()
            .map_err(|e| AuditError::Transport(e.into()))?;
        found.insert(Sink::Syslog, destination(&address, &syslog.tls)?);
    }
    if let Some(feed) = &config.fhir_feed {
        let address = url::Url::parse(feed.endpoint.url.expose().trim())
            .map_err(|e| AuditError::Transport(Box::new(e)))?;
        found.insert(Sink::FhirFeed, destination(&address, &feed.endpoint.tls)?);
    }
    Ok(found)
}

/// The destination at `address`, reached with the material of `tls`.
fn destination(address: &url::Url, tls: &TlsClientSection) -> Result<Destination, AuditError> {
    let (Some(host), Some(port)) = (address.host_str(), address.port_or_known_default()) else {
        return Err(AuditError::Transport(
            "an audit sink's address names no host and port".into(),
        ));
    };
    Ok(Destination {
        host: host.to_owned(),
        port,
        certificate_expires: certificate_expires(tls)?,
    })
}

/// When the client certificate of `tls` expires: the `notAfter` (RFC 5280
/// §4.1.2.5) of the first certificate of its PEM, the sender's own (RFC 8446
/// §4.4.2); `None` when `tls` names no identity.
fn certificate_expires(tls: &TlsClientSection) -> Result<Option<jiff::Timestamp>, AuditError> {
    let pem = match (&tls.client_identity, &tls.client_identity_file) {
        (Some(identity), _) => identity.expose().as_bytes().to_vec(),
        (None, Some(path)) => {
            std::fs::read(path).map_err(|e| AuditError::Transport(Box::new(e)))?
        }
        (None, None) => return Ok(None),
    };
    let certificate = CertificateDer::pem_slice_iter(&pem)
        .next()
        .ok_or_else(|| AuditError::Transport("a client identity holds no certificate".into()))?
        .map_err(|e| AuditError::Transport(Box::new(e)))?;
    let certificate = x509_cert::Certificate::from_der(&certificate)
        .map_err(|e| AuditError::Transport(Box::new(e)))?;
    let expires = certificate
        .tbs_certificate()
        .validity()
        .not_after
        .to_unix_duration();
    let seconds =
        i64::try_from(expires.as_secs()).map_err(|e| AuditError::Transport(Box::new(e)))?;
    jiff::Timestamp::from_second(seconds)
        .map(Some)
        .map_err(|e| AuditError::Transport(Box::new(e)))
}

#[cfg(test)]
mod tests {
    use assert_fs::prelude::*;

    use super::*;
    use crate::system_log::config::{FhirFeedConfig, SyslogConfig};

    fn secret_url(url: &str) -> ferrohealth_secret::secret_url::SecretUrl {
        ferrohealth_secret::secret_url::SecretUrl::new(url)
    }

    /// The host and port alone: no credential, path or query of the URL.
    #[test]
    fn a_destination_names_the_host_and_port_alone() {
        let mut feed = FhirFeedConfig::default();
        feed.endpoint.url = secret_url("https://user:secret@arr.example/fhir?key=secret");
        let config = AuditConfig {
            syslog: Some(SyslogConfig {
                url: secret_url("tls://syslog.example:6514"),
                ..SyslogConfig::default()
            }),
            fhir_feed: Some(feed),
            ..AuditConfig::default()
        };
        let found = destinations(&config).expect("the destinations");
        let named: Vec<(Sink, &str, u16)> = found
            .iter()
            .map(|(sink, to)| (*sink, to.host.as_str(), to.port))
            .collect();
        assert_eq!(
            named,
            vec![
                (Sink::FhirFeed, "arr.example", 443),
                (Sink::Syslog, "syslog.example", 6514)
            ]
        );
        assert!(found.values().all(|to| to.certificate_expires.is_none()));
    }

    #[test]
    fn a_client_certificate_states_when_it_expires() {
        let pki = testkit::ml_dsa::MlDsaPki::mint().expect("the material is minted");
        let dir = assert_fs::TempDir::new().expect("a temp dir");
        let identity = dir.child("identity.pem");
        identity
            .write_str(&pki.client_identity())
            .expect("the identity is written");
        let expires = certificate_expires(&TlsClientSection {
            client_identity_file: Some(identity.path().to_path_buf()),
            ..TlsClientSection::default()
        })
        .expect("the identity reads")
        .expect("it holds a certificate");
        assert!(expires > jiff::Timestamp::now(), "{expires}");
    }

    #[test]
    fn an_identity_without_a_certificate_is_refused() {
        let dir = assert_fs::TempDir::new().expect("a temp dir");
        let identity = dir.child("identity.pem");
        identity.write_str("no PEM").expect("the file is written");
        assert!(
            certificate_expires(&TlsClientSection {
                client_identity_file: Some(identity.path().to_path_buf()),
                ..TlsClientSection::default()
            })
            .is_err()
        );
    }
}
