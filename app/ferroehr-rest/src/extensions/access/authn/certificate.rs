// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The TLS client certificate a certificate-bound access token is held to.
//!
//! The listener puts the verified client certificate chain of a mutual-TLS
//! connection on each request; the authenticator holds a token whose `cnf`
//! names an `x5t#S256` to the leaf of that chain (RFC 8705 §3: the protected
//! resource "MUST obtain, from its TLS implementation layer, the client
//! certificate"). No openEHR spec governs this: our own design.

use ferrohealth_server::tls::PeerCertificates;
use ferrohealth_smart::sender::ClientCertificate;
use http::Extensions;

/// Puts the leaf of the connection's client certificate chain in
/// `extensions` as the certificate the gate holds a bound token to; a request
/// with no client certificate is left as it is.
pub(super) fn bind(extensions: &mut Extensions) {
    let leaf = extensions
        .get::<PeerCertificates>()
        .and_then(|chain| chain.0.first())
        .map(|der| ClientCertificate::from_der(der));
    if let Some(certificate) = leaf {
        extensions.insert(certificate);
    }
}
