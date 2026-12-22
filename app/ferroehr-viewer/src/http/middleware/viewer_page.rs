// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The page a refused form goes back to.

use http::header::REFERER;
use laravel::http::{Next, Request, Response, middleware};

/// The header in which each Inertia visit names the page it leaves, as a
/// path of the viewer.
pub const PAGE: &str = "x-viewer-page";

/// Takes the page an Inertia visit names as the request's `Referer`, which
/// the framework's `back` redirects to when it is of the viewer's own
/// origin.
///
/// The browser sends no `Referer`, since every page answers `no-referrer`,
/// and the page the session remembers is the last one of any tab.
#[middleware]
pub async fn viewer_page(mut request: Request, next: Next) -> Response {
    if let Some(page) = request.headers().get(PAGE).cloned() {
        request.headers_mut().insert(REFERER, page);
    }
    next.run(request).await
}
