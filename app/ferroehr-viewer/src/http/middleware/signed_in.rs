// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The gate in front of every page: a request without a live session goes
//! to the sign-in page, or to the session-expired page when its cookie
//! named a session that ended.
//!
//! A request with one carries the user's
//! credential on, with the purpose of use they chose and, on the pages of a
//! record they stated a reason for, that reason.

use ferrohealth_session::record::Held;
use ferrohealth_session::sessions::Sessions;
use laravel::container::Inject;
use laravel::http::{Next, Request, Response, middleware};
use laravel::prelude::*;

use crate::cdr::Stated;
use crate::http::middleware::readable_record::ehr_of;
use crate::preferences::Preferences;
use crate::sign_in::{EXPIRED, SIGN_IN};
use crate::views::user::credential;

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
        return Ok(Redirect::to(to).into_response());
    }
    if let Some(credential) = held.and_then(|held| credential(held, request.ip())) {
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
