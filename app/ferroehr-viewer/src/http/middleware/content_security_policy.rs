// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Content-Security-Policy, with a nonce made for each request.

use std::sync::Arc;

use ferrohealth_smart::oidc::RelyingParty;
use laravel::http::{Middleware, Next, Request, Response};
use laravel::view;

/// The policy header, enforced or, in debug mode, report-only so Vite's
/// development server runs.
#[derive(Debug, Clone)]
pub struct ContentSecurityPolicy {
    header: &'static str,
    form_action: Arc<str>,
}

impl ContentSecurityPolicy {
    /// The enforced policy for the provider `party` names.
    ///
    /// Its `form-action` admits the viewer and the origin of the
    /// provider's end-session endpoint: a browser holds every redirect a
    /// form submission follows to `form-action`, and the sign-out form is
    /// answered with a redirect to that endpoint.
    #[must_use]
    pub fn new(party: Option<&RelyingParty>) -> Self {
        // NOTE: CSP Level 3 §6.4.2 and OpenID Connect RP-Initiated Logout 1.0 §2: the
        // sign-out's redirect to the provider is a navigation form-action governs.
        let end_session = party
            .and_then(|party| party.provider().end_session_endpoint())
            .map(url::Url::origin)
            .filter(url::Origin::is_tuple);
        let form_action = match end_session {
            Some(origin) => format!("'self' {}", origin.ascii_serialization()),
            None => String::from("'self'"),
        };
        Self {
            header: "content-security-policy",
            form_action: form_action.into(),
        }
    }

    /// The same policy, report-only in `debug` mode.
    #[must_use]
    pub fn for_debug(self, debug: bool) -> Self {
        if debug {
            Self {
                header: "content-security-policy-report-only",
                ..self
            }
        } else {
            self
        }
    }
}

impl Middleware for ContentSecurityPolicy {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let nonce = laravel::str::random(32);
        view::use_csp_nonce(&nonce);
        let response = next.run(request).await;
        if response.headers().contains_key(self.header) {
            return Ok(response);
        }
        // NOTE: CSP Level 3 §6.1.1 and §8.2: scripts only by this request's nonce, and what a
        // nonced script loads; styles stay inline-capable (owner decision, FerroUI#776).
        let policy = format!(
            "default-src 'self'; script-src 'nonce-{nonce}' 'strict-dynamic'; \
             style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; \
             object-src 'none'; base-uri 'none'; form-action {}; frame-ancestors 'none'",
            self.form_action
        );
        Ok(response.with_header(self.header, policy))
    }
}
