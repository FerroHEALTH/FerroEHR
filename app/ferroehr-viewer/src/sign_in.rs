// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The user's sign-in: `ferrohealth-session`'s code flow with PKCE, its
//! store in this process and the pages the viewer draws around it.
//!
//! The access, refresh and ID tokens, and the password of a CDR account,
//! stay in [`Sessions`]; the browser holds only the
//! `__Host-ferroehr_viewer_session` cookie with an opaque id.

use std::future::Future;

use ferrohealth_session::clock::Clock;
use ferrohealth_session::cookies::CookieNames;
use ferrohealth_session::paths::LOGIN;
use ferrohealth_session::routes::{Pages, SignIn, Stopped};
use ferrohealth_session::sessions::Sessions;
use http::request::Parts;
use laravel::http::IntoResponse as _;
use laravel::inertia::{self, props};
use laravel::prelude::Redirect;

use crate::config::error::Error;
use crate::config::{DemoAccount, Settings};

/// The base name of the viewer's cookies.
pub const COOKIES: &str = "ferroehr_viewer";

/// The viewer's sign-in page.
pub const SIGN_IN: &str = "/sign-in";

/// Where a sign-out lands.
pub const SIGNED_OUT: &str = "/signed-out";

/// Where a request whose session ended lands.
pub const EXPIRED: &str = "/session-expired";

/// The ways the sign-in page offers: the provider's button, the form for a
/// CDR account, or both, and the account of a public demo.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Offer {
    /// Whether an OpenID Provider is configured.
    pub provider: bool,
    /// Whether the form for a CDR account is offered.
    pub basic: bool,
    /// The demo account the page shows, where the operator configured one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub demo_account: Option<DemoAccount>,
}

/// The pages around the sign-in: a stopped sign-in is the Inertia page
/// `Auth/Stopped` whose props say why and whether to try again.
///
/// `/login` of a viewer without a provider leads to the sign-in page, which
/// has the form.
#[derive(Debug, Clone, Copy, Default)]
pub struct ViewerPages;

impl Pages for ViewerPages {
    fn stopped(
        &self,
        parts: Parts,
        why: Stopped,
    ) -> impl Future<Output = axum::response::Response> + Send {
        // A viewer without a provider offers the form for a CDR account, or it does not start.
        let answer = if matches!(why, Stopped::NotConfigured) && parts.uri.path() == LOGIN {
            Redirect::to(SIGN_IN).status(303).into_response()
        } else {
            inertia::render(
                "Auth/Stopped",
                props! { code => why.code(), retry => why.retry() },
            )
            .with_status(why.status())
            .into_response()
        };
        std::future::ready(answer.into_http())
    }

    fn sign_in_page(&self) -> &'static str {
        SIGN_IN
    }

    fn signed_out(&self) -> &'static str {
        SIGNED_OUT
    }

    fn home(&self) -> &'static str {
        "/"
    }
}

/// The sign-in of `settings`, its session store counting on `clock`; the
/// relying party reads the provider's metadata first.
///
/// # Errors
/// Returns [`Error::Provider`] when the relying party cannot be built or the
/// provider cannot be read.
pub async fn sign_in(settings: &Settings, clock: Clock) -> Result<SignIn<ViewerPages>, Error> {
    let party = match &settings.oidc {
        Some(oidc) => Some(
            oidc.relying_party()
                .await
                .map_err(|source| Error::Provider(Box::new(source)))?,
        ),
        None => None,
    };
    let sessions = Sessions::with_clock(
        settings.session.clone(),
        CookieNames::for_console(COOKIES),
        clock,
    );
    Ok(SignIn::new(sessions, party, ViewerPages))
}
