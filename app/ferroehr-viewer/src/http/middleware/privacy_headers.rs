// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `Cache-Control: no-store`, `Referrer-Policy: no-referrer` and
//! `Cross-Origin-Opener-Policy: same-origin` on every response.

use laravel::http::{Next, Request, Response, middleware};

/// Sends `no-store`, `no-referrer` and a same-origin opener policy on every
/// response, so no page,
/// document or asset the viewer answers is kept in a browser or proxy
/// cache, and no address of the viewer, no identifier among them, reaches
/// another site as a referrer, and no page of another site that opened the
/// viewer keeps a handle on its window.
// NOTE: RFC 9111 §5.2.2.5 and W3C Referrer Policy §3.1: a cache stores no part of a
// no-store response, and no-referrer sends no Referer header at all.
// NOTE: HTML Living Standard §7.1.3 "Cross-origin opener policies".
#[middleware]
pub async fn privacy_headers(request: Request, next: Next) -> Response {
    next.run(request)
        .await
        .with_header(http::header::CACHE_CONTROL, "no-store")
        .with_header(http::header::REFERRER_POLICY, "no-referrer")
        .with_header("cross-origin-opener-policy", "same-origin")
}
