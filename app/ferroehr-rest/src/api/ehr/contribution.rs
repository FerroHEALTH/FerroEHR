// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `CONTRIBUTION` resource.
//!
//! Spec: `docs/specs/openehr/ITS-REST/specifications/docs/ehr/` (CONTRIBUTION) +
//! `specifications/operations/{contribution_create,contribution_get}.yaml`.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the handler carries the canonical fragment the \
              negotiate seam produced once (stored-content serving / commit interior)"
)]

use axum::response::Response;
use http::StatusCode;

use openehr_its::rest::generated::ehr::{ContributionCreateParams, ContributionGetParams};
use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::Contribution;

use crate::api::RequestParts;
use crate::api::definition::archetype::page;
use crate::api::ehr::CONTRIBUTION_ROOT_TAG;
use crate::negotiate;
use crate::negotiate::WireFormat;
use crate::negotiate::prefer::AppliedPreference;
use crate::overview::error::RestError;
use crate::overview::negotiate::resource::Tree;
use crate::overview::version_id::{parse_ehr_id, parse_uuid};
use crate::state::AppState;

/// The representations a CONTRIBUTION endpoint negotiates.
///
/// The canonical representations are the CONTRIBUTION itself in JSON or in
/// the XML of the ITS-XML `CONTRIBUTION` type (`Resources.md` §XML Format),
/// and the Simplified types keep the envelope canonical JSON and select only
/// the inner `versions[i].data` form ("the CONTRIBUTION envelope itself
/// remains canonical JSON", `contribution_create.yaml` §Simplified Formats).
const CONTRIBUTION_FORMATS: &[WireFormat] = &[
    WireFormat::CanonicalJson,
    WireFormat::CanonicalXml,
    WireFormat::Flat,
    WireFormat::Structured,
];

/// The `contribution_create` operation.
pub(crate) async fn create(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let created = StatusCode::CREATED;
    let base = state.config().api.base_path.clone();
    let p = parts.decode(
        ContributionCreateParams::from_request,
        ContributionCreateParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    // NOTE: a CONTRIBUTION commit is a wrapper DTO, not a single
    // canonical RM value with a defined canonical-XML shape — so it is
    // accepted as JSON only.
    let body = match negotiate::content_type_format(h) {
        Some(WireFormat::CanonicalJson) => negotiate::decode::contribution_text(h, &parts.body)?,
        Some(fmt @ (WireFormat::Flat | WireFormat::Structured)) => {
            crate::formats::dispatch::contribution_from_simplified(&state, h, &parts.body, fmt)
                .await?
                .into()
        }
        _ => {
            return Err(RestError::from(ApiError::UnsupportedMediaType(
                "a CONTRIBUTION is committed as application/json, \
                     application/openehr.wt.flat+json, or \
                     application/openehr.wt.structured+json"
                    .to_owned(),
            )));
        }
    };
    // Under `return=minimal` the response is headers-only, so the
    // composite body and its post-commit re-read are skipped
    // (`Requests_and_responses` §Representation details).
    let want_repr = negotiate::prefer::prefers(h, negotiate::prefer::Preference::Representation);
    let resp = state
        .backend()
        .ehr_contribution_commit(ehr_id, body, want_repr)
        .await?;
    // 201_CONTRIBUTION: ETag(contribution_uid) + Location; body per
    // Prefer, in the negotiated inner form on a Simplified `Accept`.
    let mut out =
        match negotiate::resolve_accept(h, CONTRIBUTION_FORMATS, WireFormat::CanonicalJson) {
            Some(fmt @ (WireFormat::Flat | WireFormat::Structured)) if want_repr => {
                let mut out = crate::formats::dispatch::contribution_to_simplified(
                    &state, created, &resp.body, fmt,
                )
                .await?;
                if let Some(meta) = &resp.meta {
                    negotiate::resource::set_resource_headers(
                        &mut out,
                        &base,
                        Tree::Ehr,
                        Some("contribution"),
                        meta,
                    );
                }
                // This branch is `want_repr` only, so the applied
                // preference is representation (§Representation details
                // negotiation).
                negotiate::prefer::set_preference_applied(
                    &mut out,
                    AppliedPreference::Representation,
                );
                out
            }
            _ => negotiate::resource::write_rm::<Contribution>(
                h,
                &base,
                created,
                created,
                Some("contribution"),
                &resp,
                CONTRIBUTION_ROOT_TAG,
            ),
        };
    if let Some(meta) = &resp.meta {
        negotiate::resource::set_notices(&mut out, &state.config().api.extensions_path(), meta);
    }
    Ok(out)
}

/// The `contribution_get` operation.
pub(crate) async fn get(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let ok = StatusCode::OK;
    let p = parts.decode(
        ContributionGetParams::from_request,
        ContributionGetParams::PARAMS,
    )?;
    let ehr_id = parse_ehr_id(&p.ehr_id)?;
    let cid = parse_uuid(&p.contribution_uid, "contribution id")?;
    // `Prefer: resolve_refs` (Requests_and_responses §Representation
    // details negotiation): versions as full ORIGINAL_VERSIONs.
    let resolve = negotiate::prefer::prefers(h, negotiate::prefer::Preference::ResolveRefs);
    let ferroehr::service::response::ContributionRead {
        body,
        redacted,
        content,
    } = state
        .backend()
        .ehr_contribution(ehr_id, cid, resolve)
        .await?;
    // A weak `ETag` on the contribution uid plus `Last-Modified` from
    // `audit.time_committed`: the released 200_CONTRIBUTION declares
    // neither, so this is our reading of the reach of the SHOULD in
    // overview §"ETag and Last-Modified".
    let meta = {
        let mut m =
            ferroehr::service::response::ResourceMeta::new(p.ehr_id.clone(), cid.to_string());
        if let Some(at) = body
            .get("audit")
            .and_then(|a| a.get("time_committed"))
            .and_then(|t| t.get("value"))
            .and_then(serde_json::Value::as_str)
            .and_then(|raw| raw.parse::<jiff::Timestamp>().ok())
        {
            m = m.with_last_modified(at);
        }
        // The access record carries the categories of the versions the
        // CONTRIBUTION committed, resolved or not (EHDS Annex II 3.2(c)).
        m = m.with_content(content);
        if redacted { m.redacted() } else { m }
    };
    // A Simplified `Accept` serializes each `versions[i].data`
    // COMPOSITION into the requested inner form of a JSON envelope
    // (`contribution_get.yaml` §Simplified Formats), and a
    // non-COMPOSITION inner payload is a 406. Resolved versions are no
    // `OBJECT_REF`s, so that body is no ITS-XML `CONTRIBUTION` and is
    // served as JSON only.
    let mut out =
        match negotiate::resolve_accept(h, CONTRIBUTION_FORMATS, WireFormat::CanonicalJson) {
            Some(fmt @ (WireFormat::Flat | WireFormat::Structured)) => {
                crate::formats::dispatch::contribution_to_simplified(&state, ok, &body, fmt).await?
            }
            _ if resolve => negotiate::body::respond(h, ok, &body),
            _ => negotiate::body::respond_rm::<Contribution>(h, ok, &body, CONTRIBUTION_ROOT_TAG),
        };
    negotiate::resource::set_versioning_headers(&mut out, &meta, Tree::Ehr);
    Ok(out)
}

/// The `contribution_list` operation.
pub(crate) async fn list(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let q = parts.query.as_deref();
    let ok = StatusCode::OK;
    // NOTE: no openEHR spec governs this — our own extension; the
    // contract defines only the by-uid CONTRIBUTION GET.
    let ehr_id_raw = parts.path.get("ehr_id").ok_or_else(|| {
        RestError::from(ApiError::BadRequest(
            "missing path parameter 'ehr_id'".to_owned(),
        ))
    })?;
    let ehr_id = parse_ehr_id(ehr_id_raw)?;
    // `offset` defaults to 0; `fetch` defaults to 20, which `0` asks for too, and
    // is capped at 100. An offset past `i64::MAX` is past the end of every list.
    let page = page(q)?;
    let offset = i64::try_from(page.offset()).unwrap_or(i64::MAX);
    let fetch = page.limit().map_or(20, |fetch| {
        i64::try_from(fetch).unwrap_or(i64::MAX).min(100)
    });
    let body = state
        .backend()
        .ehr_contribution_list_page(ehr_id, offset, fetch)
        .await?;
    // A JSON-only DTO (no spec-typed canonical-XML shape) → `respond`.
    Ok(negotiate::body::respond(h, ok, &body))
}
