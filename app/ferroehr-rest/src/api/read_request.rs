// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Reading a whole request into the [`RequestParts`] snapshot an operation
//! handler consumes, refusing what cannot be read.

use axum::extract::{FromRequestParts, RawPathParams};
use axum::response::{IntoResponse, Response};
use indexmap::IndexMap;
use openehr_its::rest::routes::{Lookup, lookup};

use bytes::Bytes;
#[cfg(feature = "multimedia")]
use std::sync::Arc;

use crate::api::RequestParts;
use crate::state::AppState;

/// Decompose a whole axum [`Request`](axum::extract::Request) into the
/// [`RequestParts`] snapshot an operation handler consumes.
///
/// It takes the whole request because `bytes::Bytes` has no `ToSchema`, so a
/// bare body extractor cannot appear in a documented handler. A canonical
/// JSON COMPOSITION commit body has its large multimedia data spooled as it
/// streams in, so the body and the text of its data are never held together
/// (#5955).
///
/// # Errors
///
/// [`UnreadableRequest`] when a path parameter or the body cannot be read; the
/// operation must not run on what was read instead.
pub(crate) async fn into_parts(
    state: &AppState,
    request: axum::extract::Request,
) -> Result<RequestParts, UnreadableRequest> {
    snapshot(Some(state), request).await
}

/// [`into_parts`], with no body spooled without a `state`.
async fn snapshot(
    state: Option<&AppState>,
    request: axum::extract::Request,
) -> Result<RequestParts, UnreadableRequest> {
    let (mut parts, body) = request.into_parts();
    let path: IndexMap<String, String> = RawPathParams::from_request_parts(&mut parts, &())
        .await
        .map_err(UnreadableRequest::Path)?
        .iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let query = parts.uri.query().map(str::to_owned);
    // The router nests this API under the base path, so `parts.uri` is already
    // group-relative, which is the path `lookup` matches.
    let route = match lookup(&parts.method, parts.uri.path()) {
        Lookup::Matched(route) => Some(route),
        Lookup::MethodNotAllowed { .. } | Lookup::NotFound => None,
    };
    let headers = parts.headers;
    #[cfg(feature = "multimedia")]
    let (body, spooled) = match state.and_then(|s| spool_for(s, route.as_ref(), &headers)) {
        Some(spool) => {
            let (body, guard) = spooled_body(spool, body).await?;
            (body, Some(Arc::new(guard)))
        }
        None => (whole_body(body).await?, None),
    };
    #[cfg(not(feature = "multimedia"))]
    let body = {
        let _: Option<&AppState> = state;
        whole_body(body).await?
    };
    Ok(RequestParts {
        path,
        query,
        headers,
        body,
        route,
        composition: super::Decoded::default(),
        #[cfg(feature = "multimedia")]
        spooled,
    })
}

/// The whole body, read at once.
async fn whole_body(body: axum::body::Body) -> Result<Bytes, UnreadableRequest> {
    axum::body::to_bytes(body, usize::MAX)
        .await
        .map_err(UnreadableRequest::from_body)
}

/// The spool for the body of a COMPOSITION create or update sent as canonical
/// JSON, when the service offloads multimedia.
#[cfg(feature = "multimedia")]
fn spool_for(
    state: &AppState,
    route: Option<&openehr_its::rest::routes::RouteMatch>,
    headers: &http::HeaderMap,
) -> Option<ferroehr_ext::multimedia::spool::BodySpool> {
    let commit = route
        .is_some_and(|r| matches!(r.operation_id, "composition_create" | "composition_update"));
    if !commit
        || crate::negotiate::content_type_format(headers)
            != Some(crate::negotiate::WireFormat::CanonicalJson)
    {
        return None;
    }
    let length = headers
        .get(http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    state.backend().body_spool(length)
}

/// The body read frame by frame through `spool`.
#[cfg(feature = "multimedia")]
async fn spooled_body(
    mut spool: ferroehr_ext::multimedia::spool::BodySpool,
    body: axum::body::Body,
) -> Result<(Bytes, ferroehr_ext::multimedia::spool::SpoolGuard), UnreadableRequest> {
    use futures::StreamExt as _;
    let mut frames = body.into_data_stream();
    while let Some(frame) = frames.next().await {
        spool.feed(&frame.map_err(UnreadableRequest::from_body)?);
    }
    Ok(spool.finish())
}

/// A request [`into_parts`] cannot snapshot, answered with its own status.
///
/// No openEHR spec governs reading a request: our own design. The statuses are
/// RFC 9110's, admitted by ITS-REST `Requests_and_responses.md` §HTTP status
/// codes.
#[derive(Debug, thiserror::Error)]
pub(crate) enum UnreadableRequest {
    /// A path parameter is not valid UTF-8 (`400`), or the handler runs
    /// outside a route, which records none (`500`).
    #[error("the request path parameters cannot be read")]
    Path(#[source] axum::extract::rejection::RawPathParamsRejection),
    /// The body is over its limit (`413`, RFC 9110 §15.5.14).
    #[error("the request body exceeds its limit")]
    TooLarge(#[source] axum::Error),
    /// The body failed to read (`400`, RFC 9110 §15.5.1).
    #[error("the request body cannot be read")]
    Body(#[source] axum::Error),
}

impl UnreadableRequest {
    /// Classifies a body read failure: over the limit or unreadable.
    fn from_body(error: axum::Error) -> Self {
        if crate::limits::exceeds_limit(&error) {
            Self::TooLarge(error)
        } else {
            Self::Body(error)
        }
    }
}

impl IntoResponse for UnreadableRequest {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            Self::Path(rejection) => (rejection.status(), rejection.body_text()),
            Self::TooLarge(_) => (
                http::StatusCode::PAYLOAD_TOO_LARGE,
                "request body exceeds its limit".to_owned(),
            ),
            Self::Body(_) => (
                http::StatusCode::BAD_REQUEST,
                "request body cannot be read".to_owned(),
            ),
        };
        crate::overview::error::status_error_response(status, &message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use bytes::Bytes;

    /// The status `into_parts` answers for `body` sent to `uri` through a
    /// router that records the `{id}` path parameter.
    async fn snapshot_status(uri: &str, body: axum::body::Body) -> http::StatusCode {
        use tower::ServiceExt as _;
        let router = Router::new().route(
            "/x/{id}",
            axum::routing::any(|request: axum::extract::Request| async move {
                match snapshot(None, request).await {
                    Ok(_) => http::StatusCode::OK.into_response(),
                    Err(unreadable) => unreadable.into_response(),
                }
            }),
        );
        let request = http::Request::builder()
            .uri(uri)
            .body(body)
            .expect("the request builds");
        router
            .oneshot(request)
            .await
            .expect("the router answers")
            .status()
    }

    #[tokio::test]
    async fn a_readable_request_is_snapshotted() {
        let status = snapshot_status("/x/1", axum::body::Body::from("{}")).await;
        assert_eq!(status, http::StatusCode::OK);
    }

    #[tokio::test]
    async fn a_body_that_fails_to_read_is_a_400() {
        let failing = axum::body::Body::from_stream(futures::stream::iter([
            Ok(Bytes::from_static(b"{")),
            Err(std::io::Error::other("connection reset")),
        ]));
        assert_eq!(
            snapshot_status("/x/1", failing).await,
            http::StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn a_body_over_its_limit_is_a_413() {
        let limited = axum::body::Body::new(http_body_util::Limited::new(
            axum::body::Body::from(vec![0_u8; 16]),
            4,
        ));
        assert_eq!(
            snapshot_status("/x/1", limited).await,
            http::StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    #[tokio::test]
    async fn a_path_parameter_that_is_not_utf8_is_a_400() {
        let status = snapshot_status("/x/%FF", axum::body::Body::empty()).await;
        assert_eq!(status, http::StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_request_outside_a_route_is_a_500() {
        let Err(unreadable) =
            snapshot(None, axum::extract::Request::new(axum::body::Body::empty())).await
        else {
            panic!("a request no route matched recorded no path parameters to read");
        };
        assert_eq!(
            unreadable.into_response().status(),
            http::StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}
