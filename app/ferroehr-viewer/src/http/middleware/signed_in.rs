// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The gate in front of every page: a request without a live session goes
//! to the sign-in page, or to the session-expired page when its cookie
//! named a session that ended, with the page to return to.
//!
//! A request with one carries the user's
//! credential on, with the purpose of use they chose and, on the pages of a
//! record they stated a reason for, that reason.

use ferrohealth_session::record::Held;
use ferrohealth_session::return_path::ReturnPath;
use ferrohealth_session::sessions::Sessions;
use http::Method;
use laravel::container::Inject;
use laravel::http::{Next, Request, Response, middleware};
use laravel::prelude::*;

use crate::cdr::Stated;
use crate::http::middleware::readable_record::ehr_of;
use crate::http::middleware::viewer_page::PAGE;
use crate::preferences::Preferences;
use crate::sign_in::{EXPIRED, SIGN_IN, page, returning};
use crate::views::user::credential;

/// The page a sign-in returns to after `request`: the page it reads, or the
/// page a write was sent from, since a write is not sent again.
fn asked_from(request: &Request) -> Option<ReturnPath> {
    if [Method::GET, Method::HEAD].contains(request.method()) {
        return request
            .uri()
            .path_and_query()
            .and_then(|asked| page(asked.as_str()));
    }
    request
        .headers()
        .get(PAGE)
        .and_then(|from| from.to_str().ok())
        .and_then(page)
}

/// Lets a request with a live session through.
///
/// # Errors
/// Fails with a `500` when the session store cannot be read.
#[middleware]
pub async fn signed_in(
    sessions: Inject<Sessions>,
    mut request: Request,
    next: Next,
) -> laravel::Result<Response> {
    let held = request.extension::<Held>();
    let to = match held {
        Some(Held::SignedIn(_)) => None,
        Some(Held::Ended | Held::TokenExpired) => Some(EXPIRED),
        Some(Held::Absent) | None => Some(SIGN_IN),
    };
    if let Some(to) = to {
        return Ok(Redirect::to(returning(to, asked_from(&request).as_ref())).into_response());
    }
    if let Some(credential) = held.and_then(credential) {
        let stated = match ehr_of(request.uri().path()) {
            Some(ehr_id) => sessions
                .justification(request.headers(), &ehr_id.to_string())
                .map_err(|error| {
                    tracing::error!(error = %error, "the session's justification did not read");
                    laravel::abort(500)
                })?
                .map(|held| Stated {
                    ehr_id,
                    purpose: held.purpose().to_owned(),
                    reason: held.reason().clone(),
                }),
            None => None,
        };
        let credential = credential
            .for_purpose(Preferences::of(&request).purpose)
            .stating(stated);
        request.extensions_mut().insert(credential);
    }
    Ok(next.run(request).await)
}
