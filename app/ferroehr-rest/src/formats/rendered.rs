// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A COMPOSITION read in canonical JSON to a client the stored gzip member
//! does not serve, or in XML, FLAT or STRUCTURED, served from its kept form.
//!
//! The version copy keeps the forms ([`ferroehr::service::ehr::rendered`]),
//! each written once per version and form from the stored bytes (#7696,
//! #7701). A
//! form this module does not serve, or a body that does not render, goes to
//! the renderers of `negotiate::body` and [`crate::formats::dispatch`], which
//! answer it as they answer any read. No openEHR spec governs the copy: our
//! own design.

use axum::response::Response;
use bytes::Bytes;
use ferroehr::service::ehr::rendered::{Form, RenderSlot};
use ferroehr::storage::stored_text::StoredText;
use http::{HeaderMap, StatusCode};
use openehr_rm::prelude::Composition;

use crate::formats::dispatch;
use crate::negotiate;
use crate::negotiate::WireFormat;

use crate::state::AppState;

/// The COMPOSITION `text` in the form `accept` names, as `slot` keeps it or
/// rendered and kept there; `None` for a form this copy does not hold, or a
/// body that does not render, which the uncached renderers answer.
pub(crate) async fn composition(
    state: &AppState,
    headers: &HeaderMap,
    accept: Option<WireFormat>,
    slot: &RenderSlot,
    text: &StoredText,
) -> Option<Response> {
    // NOTE: our own design (#7696), every failure here falls to the uncached renderers, which answer it.
    match accept? {
        WireFormat::CanonicalJson => {
            // NOTE: RFC 9110 §8.4.1, a client the stored member serves takes it as stored.
            let len = text.text_len().ok()?;
            if text.gzip().is_none() || state.precompressed().serves(headers, len) {
                return None;
            }
            if let Some(kept) = slot.get(Form::Json, text).await {
                return Some(negotiate::body::body(
                    StatusCode::OK,
                    negotiate::APPLICATION_JSON,
                    kept,
                ));
            }
            let inflated = text.bytes().ok()?.clone();
            Some(
                kept(
                    (slot, text),
                    Form::Json,
                    negotiate::APPLICATION_JSON,
                    inflated,
                )
                .await,
            )
        }
        WireFormat::CanonicalXml => {
            let ns = negotiate::accept_xml_namespace(headers)?;
            let media = negotiate::body::xml_media(ns);
            let form = Form::Xml(ns);
            if let Some(kept) = slot.get(form, text).await {
                return Some(negotiate::body::body(StatusCode::OK, media, kept));
            }
            let typed = typed(text)?;
            let xml = openehr_its::xml::runtime::to_xml(&typed, "composition", ns).ok()?;
            Some(kept((slot, text), form, media, xml.into()).await)
        }
        format @ (WireFormat::Flat | WireFormat::Structured) => {
            let wt = dispatch::web_template(state, slot.template_id()?)
                .await
                .ok()?;
            let form = if format == WireFormat::Flat {
                Form::Flat(&wt)
            } else {
                Form::Structured(&wt)
            };
            let media = if format == WireFormat::Flat {
                negotiate::APPLICATION_WT_FLAT_JSON
            } else {
                negotiate::APPLICATION_WT_STRUCTURED_JSON
            };
            if let Some(kept) = slot.get(form, text).await {
                return Some(negotiate::body::body(StatusCode::OK, media, kept));
            }
            let typed = typed(text)?;
            // NOTE: our own design (#7696), a body naming another template is rendered uncached.
            if dispatch::composition_typed_template_id(&typed).ok() != slot.template_id() {
                return None;
            }
            let (flat, media) = dispatch::simplified_text(&typed, &wt, format).ok()?;
            Some(kept((slot, text), form, media, flat.into()).await)
        }
        _ => None,
    }
}

/// The stored text read into the typed COMPOSITION.
// NOTE: our own design (#7696), a body the strict reader refuses goes to the uncached renderers.
fn typed(text: &StoredText) -> Option<Composition> {
    openehr_its::json::from_canonical_slice::<Composition>(text.bytes().ok()?).ok()
}

/// `rendered`, the stored `body` in `form`, kept in `slot` and served.
async fn kept(
    (slot, body): (&RenderSlot, &StoredText),
    form: Form<'_>,
    media: &'static str,
    rendered: Bytes,
) -> Response {
    slot.keep(form, body, rendered.clone()).await;
    negotiate::body::body(StatusCode::OK, media, rendered)
}
