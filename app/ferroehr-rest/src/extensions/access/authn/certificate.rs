// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The TLS client certificate a certificate-bound access token is held to.
//!
//! The listener puts the verified client certificate chain of a mutual-TLS
//! connection on each request; the authenticator holds a token whose `cnf`
//! names an `x5t#S256` to the leaf of that chain (RFC 8705 §3: the protected
//! resource "MUST obtain, from its TLS implementation layer, the client
//! certificate"). No openEHR spec governs this: our own design.

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use ferrohealth_server::tls::PeerCertificates;
use ferrohealth_smart::sender::ClientCertificate;

/// Puts the leaf of the connection's client certificate chain on `req` as
/// the certificate the authenticator holds a bound token to.
pub(crate) async fn from_connection(mut req: Request, next: Next) -> Response {
    let leaf = req
        .extensions()
        .get::<PeerCertificates>()
        .and_then(|chain| chain.0.first())
        .map(|der| ClientCertificate::from_der(der));
    if let Some(certificate) = leaf {
        req.extensions_mut().insert(certificate);
    }
    next.run(req).await
}
