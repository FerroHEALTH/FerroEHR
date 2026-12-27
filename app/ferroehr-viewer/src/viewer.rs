// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer app: its configuration, middleware, routes and services.

use std::process::ExitCode;

use ferrohealth_server::console_page;
use ferrohealth_session::clock::Clock;
use ferrohealth_session::routes::{SessionLayer, SignIn};
use laravel::Application;
use laravel::crypt::Cipher;
use laravel::foundation::ApplicationBuilder;
use laravel::head::Head;
use laravel::http::layer;
use laravel::http::middleware::{Timeout, TokenMismatch};
use laravel::inertia;
use laravel::prelude::*;

use crate::cdr::Cdr;
use crate::cdr::contribute::Provider;
use crate::config::error::Error;
use crate::config::{Config, REQUEST_LIMIT, Server, SignInSection, Site};
use crate::http::handlers::launch::Launch;
use crate::http::middleware::content_security_policy::ContentSecurityPolicy;
use crate::http::middleware::handle_inertia_requests::{HandleInertiaRequests, NOTICE};
use crate::http::middleware::privacy_headers::privacy_headers;
use crate::http::no_access::NoAccess;
use crate::launch::Launcher;
use crate::log::{self, request_line};
use crate::routes;
use crate::sign_in::{self, Offer, ViewerPages};
use crate::terminology::Terminology;

/// Reads the viewer's file, reads the provider it names and builds the
/// app, ready to run.
///
/// # Errors
/// Returns the [`Error`] of the file, the provider or the client.
pub fn boot() -> Result<ApplicationBuilder, Error> {
    install_tls_provider();
    let settings = Config::load()?.resolve()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Error::Runtime)?;
    let sign_in = runtime.block_on(sign_in::sign_in(&settings, Clock::system()))?;
    let cdr = Cdr::new(&settings.cdr).map_err(Error::Client)?;
    Ok(configure(
        settings.server,
        settings.site,
        settings.sign_in,
        sign_in,
        cdr,
        settings.terminology,
        settings.launch,
    ))
}

/// Runs the app of `builder` over the viewer's own log.
///
/// # Errors
/// Returns [`Error::App`] when the framework refuses the app, and
/// [`Error::Log`] when the log cannot start.
pub fn run(builder: ApplicationBuilder) -> Result<ExitCode, Error> {
    let application = builder
        .try_create()
        .map_err(|error| Error::App(Box::new(error)))?;
    let _log = log::start(&application.config().logging).map_err(Error::Log)?;
    Ok(application.run())
}

/// Installs the family TLS provider as the rustls process default, unless
/// one is installed already, so every client the viewer builds offers
/// X25519MLKEM768 first.
pub fn install_tls_provider() {
    // NOTE: RFC 10024; rustls 0.23.48 orders its default groups P-384 before
    // X25519, and reqwest builds every client over the process default.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // An `Err` means another caller installed one first, which serves.
        drop(rustls::crypto::CryptoProvider::install_default(
            std::sync::Arc::unwrap_or_clone(ferrohealth_server::tls::provider()),
        ));
    }
}

/// The viewer app behind the proxies of `server`, over `site`, the sign-in
/// `offer`, `sign_in`, `cdr`, the `terminology` server and the `launcher` of
/// SMART apps.
pub fn configure(
    server: Server,
    site: Site,
    offer: SignInSection,
    sign_in: SignIn<ViewerPages>,
    cdr: Cdr,
    terminology: Terminology,
    launcher: Option<Launcher>,
) -> ApplicationBuilder {
    let sessions = sign_in.sessions().clone();
    let named = site.clone();
    let provider = Provider(
        sign_in
            .party()
            .map(|party| party.provider().issuer().to_owned()),
    );
    let offer = Offer {
        provider: sign_in.party().is_some(),
        basic: offer.basic,
        demo_account: offer.demo_account,
    };
    Application::configure()
        .with_config(|config, _| {
            // The product names every page's title, whatever `APP_NAME` says.
            config.app.name = String::from("FerroEHR");
            // NOTE: NIST SP 800-38D; laravel-rust 0.6 encryption.md, "Configuration": cookies
            // default to AES-256-CBC, so the viewer seals them with AES-256-GCM.
            config.app.cipher = Cipher::Aes256Gcm;
        })
        .with_head(|head, config| {
            head.defaults(Head::new().title_template(format!("%s - {}", config.app.name)));
        })
        .with_errors(|errors, _| {
            // NOTE: laravel-rust 0.6 inertia.md, "Expired pages": a 303 sends an expired form
            // back with a GET, and the notice is a message key, never text.
            errors.render(|_: &TokenMismatch, request, _| {
                request
                    .header("X-Inertia")
                    .is_some()
                    .then(|| Redirect::back().status(303).with(NOTICE, "pageExpired"))
            });
            errors
                .status::<NoAccess>(403)
                .render(|refused: &NoAccess, request, status| refused.page(request, status));
        })
        .with_middleware({
            let policy = ContentSecurityPolicy::new(sign_in.party());
            let shared = HandleInertiaRequests {
                site,
                cdr: cdr.clone(),
                launch: launcher.as_ref().map_or_else(Vec::new, Launcher::offers),
                sessions: sessions.clone(),
            };
            move |middleware, config| {
                // NOTE: RFC 7239 §8.1: a forwarded header is believed only from a proxy the
                // operator names, and only the two a proxy is asked to set.
                middleware.trust_proxies(server.trusted_proxies.iter().map(ToString::to_string));
                middleware.trust_forwarded_headers(["X-Forwarded-For", "X-Forwarded-Proto"]);
                middleware.append(policy.for_debug(config.app.debug));
                middleware.append(privacy_headers);
                middleware.append(layer(axum::middleware::from_fn(console_page::referer)));
                middleware.web(move |web| {
                    web.append(request_line)
                        .append(Timeout::after(REQUEST_LIMIT))
                        .append(layer(SessionLayer::new(sign_in)))
                        .append(inertia::middleware(shared));
                });
            }
        })
        .with_routing(|routing, _| {
            routing.web(routes::web).health("/up");
        })
        .with_services(move |app| {
            app.instance(cdr);
            app.instance(terminology);
            app.instance(sessions);
            app.instance(offer);
            app.instance(named);
            app.instance(provider);
            app.instance(Launch(launcher));
        })
}
