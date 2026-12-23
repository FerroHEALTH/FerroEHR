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
use crate::sign_in::{Offer, SIGNED_OUT, page_in};

/// `GET /sign-in`: the sign-in page with the ways the viewer offers and
/// the page to return to; a user who is signed in goes there, or home.
///
/// # Errors
/// Fails when the page cannot be rendered.
pub async fn sign_in(offer: Inject<Offer>, request: Request) -> laravel::Result<Response> {
    let back = page_in(request.uri().query()).map(|back| back.as_str().to_owned());
    if matches!(request.extension::<Held>(), Some(Held::SignedIn(_))) {
        return Ok(Redirect::to(back.as_deref().unwrap_or("/")).into_response());
    }
    Ok(inertia::render("Auth/SignIn", props! { offer => &*offer, back => back }).into_response())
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
/// name and password, and goes to the page its address names, or home.
///
/// The password stays in the session store in this process, as a provider's
/// token does, and every call to the CDR sends it with HTTP Basic.
///
/// # Errors
/// Answers `404` when the viewer offers no account form, goes back with the
/// error `account` when the CDR refuses the account and `unavailable` when it
/// cannot be asked, and fails with a `500` when the session cannot be kept.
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
    let back = page_in(request.uri().query());
    let input: AccountInput = request.validate().await?;
    let credential = Credential::basic(input.username.clone(), Secret::new(input.password.clone()));
    if let Err(error) = cdr.check(&credential).await {
        let failure = error.failure();
        tracing::info!(kind = ?failure.kind, status = ?failure.status, "a CDR account sign-in was refused");
        let refused = error.refused() == Some(StatusCode::UNAUTHORIZED);
        laravel::validation::invalid!(account => if refused { "account" } else { "unavailable" });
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
    Ok(
        Redirect::to(back.as_ref().map_or("/", |back| back.as_str()))
            .into_response()
            .with_header(http::header::SET_COOKIE, cookie),
    )
}

/// `GET /signed-out` and `GET /session-expired`: the page a sign-out, or a
/// request whose session ended, lands on.
///
/// Each clears the encrypted history, so the back button shows no page of
/// the session. The expired page carries the page to return to on to the
/// sign-in.
///
/// # Errors
/// Fails when the page cannot be rendered.
pub async fn ended(request: Request) -> laravel::Result<Response> {
    let (component, back) = if request.uri().path() == SIGNED_OUT {
        ("Auth/SignedOut", None)
    } else {
        ("Auth/SessionExpired", page_in(request.uri().query()))
    };
    let back = back.map(|back| back.as_str().to_owned());
    // NOTE: laravel-rust 0.4 inertia.md, "History encryption": clearing the history
    // rotates its key, so no page of the ended session decrypts again.
    Ok(inertia::render(component, props! { back => back })
        .clear_history()
        .into_response())
}
