// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `Cache-Control: no-store` and `Referrer-Policy: no-referrer` on every
//! response.

use laravel::http::{Next, Request, Response, middleware};

/// Sends `no-store` and `no-referrer` on every response, so no page,
/// document or asset the viewer answers is kept in a browser or proxy
/// cache, and no address of the viewer, no identifier among them, reaches
/// another site as a referrer.
// NOTE: RFC 9111 §5.2.2.5 and W3C Referrer Policy §3.1: a cache stores no part of a
// no-store response, and no-referrer sends no Referer header at all.
#[middleware]
pub async fn privacy_headers(request: Request, next: Next) -> Response {
    next.run(request)
        .await
        .with_header(http::header::CACHE_CONTROL, "no-store")
        .with_header(http::header::REFERRER_POLICY, "no-referrer")
}
