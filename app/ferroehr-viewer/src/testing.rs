// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer app as its tests build it: the files under this crate, no
//! SSR and Laravel's session in memory.

use ferrohealth_session::routes::SignIn;
use laravel::foundation::ApplicationBuilder;

use crate::cdr::Cdr;
use crate::config::{Server, SignInSection, Site};
use crate::launch::Launcher;
use crate::sign_in::ViewerPages;
use crate::terminology::Terminology;

/// The viewer behind the proxies of `server`, over `site`, the sign-in
/// `offer`, `sign_in`, `cdr`, `terminology` and `launcher`, configured for a test.
pub fn configure(
    server: Server,
    site: Site,
    offer: SignInSection,
    sign_in: SignIn<ViewerPages>,
    cdr: Cdr,
    terminology: Terminology,
    launcher: Option<Launcher>,
) -> ApplicationBuilder {
    crate::viewer::configure(server, site, offer, sign_in, cdr, terminology, launcher)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "false"),
            // A key made up for the tests, one for every app, as the copies of a deployment share theirs.
            (
                "APP_KEY",
                "base64:c3ludGhldGljLXNjcmVlbnMta2V5LTMyLWJ5dGVzISE=",
            ),
            ("APP_URL", "https://viewer.example.org"),
            ("CACHE_STORE", "memory"),
            ("INERTIA_SSR", "false"),
            ("SESSION_DRIVER", "memory"),
        ])
}
