// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer app as its tests build it: the files under this crate, no
//! SSR, no span export and Laravel's session in memory.

use ferrohealth_session::routes::SignIn;
use laravel::foundation::ApplicationBuilder;

use crate::cdr::Cdr;
use crate::config::{Server, SignInSection, Site};
use crate::launch::Launcher;
use crate::sign_in::ViewerPages;

/// The viewer behind the proxies of `server`, over `site`, the sign-in
/// `offer`, `sign_in`, `cdr` and `launcher`, configured for a test.
pub fn configure(
    server: Server,
    site: Site,
    offer: SignInSection,
    sign_in: SignIn<ViewerPages>,
    cdr: Cdr,
    launcher: Option<Launcher>,
) -> ApplicationBuilder {
    crate::viewer::configure(server, site, offer, sign_in, cdr, launcher)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "false"),
            ("APP_URL", "https://viewer.example.org"),
            ("CACHE_STORE", "memory"),
            ("INERTIA_SSR", "false"),
            ("OTEL_SDK_DISABLED", "true"),
            ("SESSION_DRIVER", "memory"),
        ])
}
