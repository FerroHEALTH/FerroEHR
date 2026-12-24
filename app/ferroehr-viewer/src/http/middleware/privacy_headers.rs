// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `Cache-Control`, `Referrer-Policy: no-referrer` and
//! `Cross-Origin-Opener-Policy: same-origin` on every response: `no-store` on
//! all of them but the built assets, whose names carry the hash of their
//! content.

use http::{HeaderValue, StatusCode};
use laravel::http::{Next, Request, Response, middleware};

/// The path the build's hashed files are served under.
const ASSETS: &str = "/build/assets/";

/// The characters of the content hash the build ends a file's stem with.
const HASH: usize = 8;

/// What a page, a document or any other answer of the viewer says.
const NO_STORE: HeaderValue = HeaderValue::from_static("no-store");

/// What a built asset says: a year, and never asked for again within it.
const IMMUTABLE: HeaderValue = HeaderValue::from_static("public, max-age=31536000, immutable");

/// Sends `no-store`, `no-referrer` and a same-origin opener policy, so no page
/// or document the viewer answers is kept in a browser or proxy cache, no
/// address of the viewer, no identifier among them, reaches another site as a
/// referrer, and no page of another site that opened the viewer keeps a handle
/// on its window. A built asset is the same bytes for everybody and is kept.
// NOTE: RFC 9111 §5.2.2.5, RFC 8246 §2 and W3C Referrer Policy §3.1: a cache stores no part of a
// no-store response, an immutable one is not revalidated, and no-referrer sends no Referer.
// NOTE: HTML Living Standard §7.1.3 "Cross-origin opener policies".
#[middleware]
pub async fn privacy_headers(request: Request, next: Next) -> Response {
    let asset = is_hashed_asset(request.uri().path());
    let response = next.run(request).await;
    let cache = if asset && response.status() == StatusCode::OK {
        IMMUTABLE
    } else {
        NO_STORE
    };
    response
        .with_header(http::header::CACHE_CONTROL, cache)
        .with_header(http::header::REFERRER_POLICY, "no-referrer")
        .with_header("cross-origin-opener-policy", "same-origin")
}

/// Whether `path` names a built file by its content: one file right under
/// [`ASSETS`] whose stem ends in `-` and the hash (`app-gaeZR4Vj.css`).
fn is_hashed_asset(path: &str) -> bool {
    path.strip_prefix(ASSETS)
        .filter(|name| !name.contains('/'))
        .and_then(|name| name.split_once('.'))
        .and_then(|(stem, _)| stem.split_at_checked(stem.len().checked_sub(HASH + 1)?))
        .is_some_and(|(name, hash)| {
            !name.is_empty()
                && hash.strip_prefix('-').is_some_and(|hash| {
                    hash.bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                })
        })
}

#[cfg(test)]
mod tests {
    use super::is_hashed_asset;

    #[test]
    fn a_file_named_by_its_content_is_a_hashed_asset() {
        for path in [
            "/build/assets/app-gaeZR4Vj.css",
            "/build/assets/Tags-C-FOnty_.js",
            "/build/assets/inter-latin-wght-normal-Dx4kXJAl.woff2",
        ] {
            assert!(is_hashed_asset(path), "{path}");
        }
    }

    #[test]
    fn every_other_path_is_not() {
        for path in [
            "/",
            "/build/manifest.json",
            "/build/assets/",
            "/build/assets/app.js",
            "/build/assets/-gaeZR4Vj.js",
            "/build/assets/app-short.js",
            "/build/assets/app-gaeZR4V%.js",
            "/build/assets/deeper/app-gaeZR4Vj.js",
            "/record/build/assets/app-gaeZR4Vj.js",
            "/favicon.svg",
        ] {
            assert!(!is_hashed_asset(path), "{path}");
        }
    }
}
