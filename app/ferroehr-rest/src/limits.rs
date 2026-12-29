// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Per-route-family request-body limits.
//!
//! The ceiling `server.body_limit` stays outermost at the bulk tier, and the
//! API's request layer applies the narrower
//! [`ApiConfig::body_limit`](ferroehr::config::rest::ApiConfig::body_limit)
//! everywhere else, since an outer, tighter limit would refuse a body before an
//! inner, wider one saw it. It buffers, so a chunked upload over the limit is a
//! real `413`. A canonical JSON COMPOSITION commit with multimedia offload on
//! is buffered through the offload's spool instead, which keeps the large
//! `DV_MULTIMEDIA.data` of the body as its decoded bytes (#5955).
//!
//! No openEHR spec bounds a request body — our own design. The status is
//! RFC 9110 §15.5.14's, admitted by ITS-REST
//! `specifications/docs/overview/Requests_and_responses.md` §HTTP status codes
//! as an additional, non-conflicting code.

use axum::body::Body;
use axum::extract::Request;
use axum::response::Response;
use http::StatusCode;
use http::header::CONTENT_LENGTH;

use crate::overview::error::status_error_response;
use crate::state::AppState;

/// The path fragments that select the bulk tier, matched against the request
/// path after the ITS-REST base path.
const BULK_PATH_FRAGMENTS: [&str; 2] = ["/definition/template", "/message/import"];

/// Returns the body limit that applies to `path`: the `ceiling` on a bulk
/// route or when no clinical tier is set, the clinical tier otherwise.
fn limit_for(path: &str, clinical: Option<usize>, ceiling: usize) -> usize {
    let bulk = BULK_PATH_FRAGMENTS
        .iter()
        .any(|fragment| path.contains(fragment));
    match clinical {
        Some(tier) if !bulk => tier.min(ceiling),
        _ => ceiling,
    }
}

/// `request` with its body buffered under its route family's limit.
///
/// # Errors
/// The `413` of a body over the limit, the `400` of one that cannot be read, and
/// that of a request with a character no text can hold ([`crate::nul`]).
pub(crate) async fn bounded(state: &AppState, request: Request) -> Result<Request, Box<Response>> {
    crate::nul::refuse_in_uri(request.uri())?;
    let config = state.config();
    let limit = limit_for(
        request.uri().path(),
        // NOTE: `FerroEhrConfig::validate` refuses a tier that does not fit `usize`.
        config
            .api
            .body_limit
            .and_then(|tier| usize::try_from(tier.bytes()).ok()),
        config.server.body_limit_bytes(),
    );

    let declared = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.parse::<usize>().ok());
    if declared.is_some_and(|length| length > limit) {
        return Err(Box::new(too_large(limit)));
    }

    let (parts, body) = request.into_parts();
    #[cfg(feature = "multimedia")]
    if let Some(spool) = spool_for(state, &parts) {
        let (bytes, guard) = spooled(body, limit, spool).await?;
        crate::nul::refuse_in_body(&parts.headers, &bytes)?;
        let mut parts = parts;
        parts.extensions.insert(std::sync::Arc::new(guard));
        return Ok(Request::from_parts(parts, Body::from(bytes)));
    }
    let bytes = buffer(body, limit).await?;
    crate::nul::refuse_in_body(&parts.headers, &bytes)?;
    Ok(Request::from_parts(parts, Body::from(bytes)))
}

/// The spool of a COMPOSITION create or update sent as canonical JSON, when
/// the service offloads multimedia.
#[cfg(feature = "multimedia")]
fn spool_for(
    state: &AppState,
    parts: &http::request::Parts,
) -> Option<ferroehr_ext::multimedia::spool::BodySpool> {
    let matched = parts.extensions.get::<axum::extract::MatchedPath>()?;
    let relative = crate::api::Namespaces::of(&state.config().api)
        .relative(matched.as_str())?
        .to_owned();
    let commit = openehr_its::rest::generated::ehr::ROUTES
        .iter()
        .filter(|(_, _, op)| matches!(*op, "composition_create" | "composition_update"))
        .any(|(method, path, _)| {
            parts.method.as_str() == *method && crate::api::normalize_path(path) == relative
        });
    let canonical = crate::negotiate::content_type_format(&parts.headers)
        == Some(crate::negotiate::WireFormat::CanonicalJson);
    if !commit || !canonical {
        return None;
    }
    let length = parts
        .headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.parse::<u64>().ok());
    state.backend().body_spool(length)
}

/// Reads `body` under `limit` frame by frame through `spool`, with the
/// refusals of [`buffer`].
#[cfg(feature = "multimedia")]
async fn spooled(
    body: Body,
    limit: usize,
    mut spool: ferroehr_ext::multimedia::spool::BodySpool,
) -> Result<(bytes::Bytes, ferroehr_ext::multimedia::spool::SpoolGuard), Box<Response>> {
    use http_body_util::BodyExt as _;
    let mut body = http_body_util::Limited::new(body, limit);
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|error| {
            Box::new(if error.is::<http_body_util::LengthLimitError>() {
                too_large(limit)
            } else {
                status_error_response(StatusCode::BAD_REQUEST, "request body cannot be read")
            })
        })?;
        // NOTE: RFC 9110 §6.5, a trailer frame carries no content.
        if let Ok(data) = frame.into_data() {
            spool.feed(&data);
        }
    }
    Ok(spool.finish())
}

/// Collects `body` under `limit`: over it is the `413`, any other read failure
/// the `400` (RFC 9110 §15.5.1), never an empty or truncated body.
async fn buffer(body: Body, limit: usize) -> Result<bytes::Bytes, Box<Response>> {
    axum::body::to_bytes(body, limit).await.map_err(|error| {
        Box::new(if exceeds_limit(&error) {
            too_large(limit)
        } else {
            status_error_response(StatusCode::BAD_REQUEST, "request body cannot be read")
        })
    })
}

/// Whether a body read failed because the body is over its limit: an
/// [`http_body_util::LengthLimitError`] anywhere in the cause chain.
pub(crate) fn exceeds_limit(error: &axum::Error) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = cause {
        if current.is::<http_body_util::LengthLimitError>() {
            return true;
        }
        cause = current.source();
    }
    false
}

/// The `413` refusal as problem details.
///
/// The message names the limit and the configuration key that raises it, and
/// nothing else — an operator can act on it and a caller learns no internal
/// detail (the OWASP REST Security Cheat Sheet's error-hygiene control).
fn too_large(limit: usize) -> Response {
    status_error_response(
        StatusCode::PAYLOAD_TOO_LARGE,
        &format!(
            "request body exceeds the {limit}-byte limit for this route \
             (raise `api.body_limit` or `server.body_limit`)"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body whose stream fails after `prefix` bytes.
    fn failing_body(prefix: &'static [u8]) -> Body {
        Body::from_stream(futures::stream::iter([
            Ok(bytes::Bytes::from_static(prefix)),
            Err(std::io::Error::other("connection reset")),
        ]))
    }

    #[tokio::test]
    async fn a_body_over_the_limit_is_a_413() {
        let refusal = buffer(Body::from(vec![0_u8; CEILING + 1]), CEILING)
            .await
            .expect_err("over the limit");
        assert_eq!(refusal.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn a_body_that_fails_to_read_is_a_400_not_a_413() {
        let refusal = buffer(failing_body(b"{"), CEILING)
            .await
            .expect_err("the read fails");
        assert_eq!(refusal.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_body_within_the_limit_is_kept_whole() {
        let bytes = buffer(Body::from("{}"), CEILING)
            .await
            .expect("within the limit");
        assert_eq!(bytes.as_ref(), b"{}");
    }

    const CLINICAL: usize = 16;
    const CEILING: usize = 64;

    #[test]
    fn clinical_paths_take_the_clinical_tier() {
        for path in [
            "/ferroehr/rest/openehr/v1/ehr/x/composition",
            "/ferroehr/rest/openehr/v1/query/aql",
        ] {
            assert_eq!(limit_for(path, Some(CLINICAL), CEILING), CLINICAL, "{path}");
        }
    }

    #[test]
    fn bulk_paths_take_the_ceiling() {
        for path in [
            "/ferroehr/rest/openehr/v1/definition/template/adl1.4",
            "/ferroehr/rest/openehr/v1/message/import",
            "/ferroehr/rest/openehr/v1/message/import/abc",
        ] {
            assert_eq!(
                limit_for(path, Some(CLINICAL), CEILING),
                CEILING,
                "{path} must take the ceiling"
            );
        }
    }

    /// Without a clinical tier every route takes the ceiling, and a tier above
    /// the ceiling never widens it.
    #[test]
    fn the_ceiling_covers_every_tier() {
        let clinical = "/ferroehr/rest/openehr/v1/ehr";
        assert_eq!(limit_for(clinical, None, CEILING), CEILING);
        assert_eq!(limit_for(clinical, Some(99), CEILING), CEILING);
    }
}
