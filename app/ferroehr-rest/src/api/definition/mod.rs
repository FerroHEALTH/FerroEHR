// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ITS-REST **definition API** (Release-1.1.0, STABLE).
//!
//! Governing spec: `docs/specs/openehr/ITS-REST/specifications/docs/definition/`.
//! The group is split along the three spec resources the OAS `tags` name —
//! `ADL1.4`, `ADL2`, and `Query` — one module each, whose handlers the
//! routes of `openapi_routes` call directly:
//!
//! `archetype` and `conversion` sit beside them as **our own extension**: the
//! upload of an ADL 1.4 archetype and its conversion to ADL 2, which no ITS-REST
//! operation governs.

pub(crate) mod archetype;
pub(crate) mod conversion;
pub(crate) mod openapi_routes;
mod stored_query;
mod template_adl14;
mod template_adl2;

use ferroehr::service::definition::types::TemplateListFilter;
use ferroehr::service::list::Page;
use openehr_its::rest::runtime::ApiError;

use crate::overview::error::RestError;

// The `adl1.4/{id}/example` handler negotiates the Simplified-Formats
// (FLAT/STRUCTURED) representations through the shared `crate::formats::dispatch`
// adapter, called by its full path (no module alias).

/// Renders an example party (the example of a demographic template) as
/// canonical JSON or XML, or `None` when `example` is not a party.
///
/// The ITS-REST example operation answers the five party classes beside
/// COMPOSITION (`responses/200_Template_example_retrieved.yaml`). The
/// Simplified Formats RM mapping (`simplified_formats/master05-rm_mapping.adoc`)
/// maps no demographic party class, so a FLAT or STRUCTURED `Accept` on a party
/// example is the `406` the canonical negotiation answers.
#[expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the example is the canonical value the \
              generator produced"
)]
fn party_example_response(
    headers: &http::HeaderMap,
    example: &serde_json::Value,
) -> Option<axum::response::Response> {
    use crate::negotiate::body::respond_rm;
    use openehr_rm::prelude::{Agent, Group, Organisation, Person, Role};
    let ok = http::StatusCode::OK;
    let response = match example.get("_type").and_then(serde_json::Value::as_str)? {
        "PERSON" => respond_rm::<Person>(headers, ok, example, openehr_its::xml::LOCATABLE_ROOT),
        "ORGANISATION" => {
            respond_rm::<Organisation>(headers, ok, example, openehr_its::xml::LOCATABLE_ROOT)
        }
        "GROUP" => respond_rm::<Group>(headers, ok, example, openehr_its::xml::LOCATABLE_ROOT),
        "AGENT" => respond_rm::<Agent>(headers, ok, example, openehr_its::xml::LOCATABLE_ROOT),
        "ROLE" => respond_rm::<Role>(headers, ok, example, openehr_its::xml::LOCATABLE_ROOT),
        _ => return None,
    };
    Some(response)
}

/// The response of a generated `example` that needs no canonical value: a
/// party example in canonical JSON or XML, or a COMPOSITION example in
/// canonical JSON, written straight from its built tree. Otherwise the
/// COMPOSITION's canonical value, for the XML, FLAT and STRUCTURED forms.
///
/// # Errors
/// The `500` of an example that does not serialize, which a built example
/// never is.
#[expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the canonical value the XML and Simplified \
              Formats renderers of an example take"
)]
fn example_response(
    headers: &http::HeaderMap,
    formats: &[crate::negotiate::WireFormat],
    example: openehr_sdt::flat::example::Example,
) -> Result<std::ops::ControlFlow<axum::response::Response, serde_json::Value>, RestError> {
    use crate::negotiate::WireFormat;
    use openehr_sdt::flat::example::Example;
    use std::ops::ControlFlow;
    match example {
        Example::Party(party) => Ok(match party_example_response(headers, &party) {
            Some(response) => ControlFlow::Break(response),
            None => ControlFlow::Continue(party),
        }),
        Example::Composition(composition) => {
            if crate::negotiate::resolve_accept(headers, formats, WireFormat::CanonicalJson)
                != Some(WireFormat::CanonicalJson)
            {
                return Ok(ControlFlow::Continue(composition.to_value()));
            }
            let text = composition.to_json().map_err(|e| {
                RestError::from(crate::overview::error::internal_fault(
                    "serialize the template example",
                    &e,
                ))
            })?;
            Ok(ControlFlow::Break(crate::negotiate::body::body(
                http::StatusCode::OK,
                crate::negotiate::APPLICATION_JSON,
                text,
            )))
        }
    }
}

/// Fold the wire `template_id`/`concept`/`version`/`offset`/`fetch` query
/// parameters (decoded on both `definition_template_*_list` operations) into the
/// [`TemplateListFilter`] + [`Page`] the `FerroEhrService` template list
/// methods carry. `offset` defaults to `0` (`parameters/query/offset.yaml`); a `fetch`
/// of `0`/absent is normalized to "all" by [`Page::limit`].
///
/// # Errors
/// A `400` naming a negative `offset` or `fetch`.
fn list_filter_and_page(
    template_id: Option<String>,
    concept: Option<String>,
    version: Option<String>,
    offset: Option<i64>,
    fetch: Option<i64>,
) -> Result<(TemplateListFilter, Page), RestError> {
    let count = |key, value: Option<i64>| {
        value
            .map(|rows| {
                u64::try_from(rows).map_err(|_negative| {
                    RestError::from(ApiError::BadRequest(format!(
                        "query parameter `{key}` must be a non-negative integer, got \"{rows}\""
                    )))
                })
            })
            .transpose()
    };
    let filter = TemplateListFilter {
        template_id,
        concept,
        version,
    };
    let page = Page {
        item_offset: count("offset", offset)?,
        items_to_fetch: count("fetch", fetch)?,
    };
    Ok((filter, page))
}
