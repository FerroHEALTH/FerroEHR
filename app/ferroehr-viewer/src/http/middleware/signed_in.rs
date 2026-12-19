// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The gate in front of every page: a request without a live session goes
//! to the sign-in page, or to the session-expired page when its cookie
//! named a session that ended.

use ferrohealth_session::record::Held;
use laravel::http::{Next, Request, Response, middleware};
use laravel::prelude::*;

use crate::sign_in::{EXPIRED, SIGN_IN};

/// Lets a request with a live session through.
#[middleware]
pub async fn signed_in(request: Request, next: Next) -> laravel::Result<Response> {
    let to = match request.extension::<Held>() {
        Some(Held::SignedIn(_)) => return Ok(next.run(request).await),
        Some(Held::Ended | Held::TokenExpired) => EXPIRED,
        Some(Held::Absent) | None => SIGN_IN,
    };
    Ok(Redirect::to(to).into_response())
}
