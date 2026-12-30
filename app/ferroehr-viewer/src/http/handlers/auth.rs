// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The pages around the sign-in: sign in, the CDR account form, signed out
//! and session expired.

use ferrohealth_secret::secret::Secret;
use ferrohealth_session::record::{Held, SignedIn};
use ferrohealth_session::sessions::Sessions;
use http::StatusCode;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::cdr::{Cdr, Credential};
use crate::sign_in::{Offer, SIGNED_OUT};

/// `GET /sign-in`: the sign-in page with the ways the viewer offers; a user
/// who is signed in goes home.
///
/// # Errors
/// Fails when the page cannot be rendered.
pub async fn sign_in(offer: Inject<Offer>, request: Request) -> laravel::Result<Response> {
    if matches!(request.extension::<Held>(), Some(Held::SignedIn(_))) {
        return Ok(Redirect::to("/").into_response());
    }
    Ok(inertia::render("Auth/SignIn", props! { offer => &*offer }).into_response())
}

/// The user name and password of a CDR account.
#[laravel::input]
#[validate(anyone)]
pub struct AccountInput {
    /// The account's user name.
    #[validate(required.message("username"))]
    username: String,
    /// The account's password.
    #[validate(required.message("password"))]
    password: String,
}

impl std::fmt::Debug for AccountInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountInput").finish_non_exhaustive()
    }
}

/// `POST /sign-in`: signs a CDR account in, once the CDR accepts its user
/// name and password, and goes home.
///
/// The password stays in the session store in this process, as a provider's
/// token does, and every call to the CDR sends it with HTTP Basic.
///
/// # Errors
/// Answers `404` when the viewer offers no account form, goes back with the
/// error `account` when the CDR does not accept the user name and password, `forbidden`
/// when it accepts them and refuses the read, and `unavailable` when it cannot be
/// asked, and fails with a `500` when the session cannot be kept.
pub async fn basic(
    offer: Inject<Offer>,
    cdr: Inject<Cdr>,
    sessions: Inject<Sessions>,
    request: Request,
) -> laravel::Result<Response> {
    if !offer.basic {
        laravel::abort!(404);
    }
    let headers = request.headers().clone();
    let address = request.ip();
    let input: AccountInput = request.validate().await?;
    let credential = Credential::basic(
        input.username.clone(),
        Secret::new(input.password.clone()),
        address,
    );
    if let Err(error) = cdr.check(&credential).await {
        let failure = error.failure();
        tracing::info!(kind = ?failure.kind, status = ?failure.status, "a CDR account sign-in was refused");
        laravel::validation::invalid!(account => match error.refused() {
            Some(StatusCode::UNAUTHORIZED) => "account",
            Some(StatusCode::FORBIDDEN) => "forbidden",
            _ => "unavailable",
        });
    }
    let cookie = sessions
        .establish(
            &headers,
            SignedIn::basic(input.username, Secret::new(input.password)),
        )
        .map_err(|error| {
            tracing::error!(error = %error, "the session of a CDR account could not be kept");
            laravel::abort(500)
        })?;
    Ok(Redirect::to("/")
        .into_response()
        .with_header(http::header::SET_COOKIE, cookie))
}

/// `GET /signed-out` and `GET /session-expired`: the page a sign-out, or a
/// request whose session ended, lands on. Each clears the encrypted
/// history, so the back button shows no page of the session.
///
/// # Errors
/// Fails when the page cannot be rendered.
pub async fn ended(request: Request) -> laravel::Result<Response> {
    let component = if request.uri().path() == SIGNED_OUT {
        "Auth/SignedOut"
    } else {
        "Auth/SessionExpired"
    };
    // NOTE: laravel-rust 0.6 inertia.md, "History encryption": clearing the history
    // rotates its key, so no page of the ended session decrypts again.
    Ok(inertia::render(component, props! {})
        .clear_history()
        .into_response())
}
