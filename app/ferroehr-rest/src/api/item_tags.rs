// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `ITEM_TAG` write-wrapper seam, shared by every API group that accepts it.
//!
//! Governing spec: `Requests_and_responses.md` §"openehr-item-tag and
//! openehr-version-item-tag". The two wrapper headers are "convenient wrappers
//! around the dedicated `ITEM_TAG` operations", so a group that offers them offers
//! exactly the same judgement, the same target resolution and the same echo as
//! every other group: one implementation lives here, and the EHR and demographic
//! dispatchers consume it.

use axum::response::Response;
use http::{HeaderMap, HeaderName, StatusCode};

use openehr_its::rest::generated::common::UpdateItemTag;
use openehr_rm::prelude::ItemTag;

use ferroehr::ids::EhrId;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr::tags::{refuse_repeated_tag, tags_state};
use ferroehr::service::version_update::HeaderTags;

use ferroehr::versioning::object_version_id::parse_uid_based_id;

use crate::api::RequestParts;
use crate::overview::error::RestError;
use crate::overview::item_tag_header::{
    H_ITEM_TAG, H_VERSION_ITEM_TAG, ItemTagHeaderEntry, emit_item_tag_header,
    item_tag_to_header_entry, parse_item_tag_header, validate_item_tag_entries,
};
use crate::overview::negotiate::prefer::{Preference, prefers};
use crate::state::AppState;

/// The resource family a wrapper-header write addresses, and with it the
/// service seam that stores the tags.
///
/// The headers tag "change-controlled resources that have dedicated `ITEM_TAG`
/// operations: COMPOSITION, `EHR_STATUS` and the demographic PARTY types"
/// (`Requests_and_responses.md` §"openehr-item-tag and
/// openehr-version-item-tag"); a PARTY reaches its tags through the demographic
/// service seam.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TagTarget {
    /// Change-controlled EHR content, named by its RM type
    /// (`COMPOSITION`/`EHR_STATUS`) within one EHR.
    EhrContent {
        /// The EHR that owns the tagged content.
        ehr_id: EhrId,
        /// The RM type name of the tagged content.
        target_type: &'static str,
    },
    /// A demographic PARTY of one kind.
    Party(PartyKind),
}

/// Echoes the lists a write stored for its wrapper headers onto its response:
/// each in the order a read serves it, one per header, and none for a header the
/// request did not carry.
///
/// The write stores the lists whole or not at all, so what it was given is what is
/// stored.
pub(crate) fn echo_written(resp: &mut Response, tags: &HeaderTags) {
    for (name, list) in [
        (H_ITEM_TAG, &tags.object),
        (H_VERSION_ITEM_TAG, &tags.version),
    ] {
        let mut entries: Vec<ItemTagHeaderEntry> = list
            .iter()
            .flatten()
            .map(|tag| ItemTagHeaderEntry {
                key: tag.key.clone(),
                value: tag.value.clone(),
                target_path: tag.target_path.clone().filter(|path| !path.is_empty()),
            })
            .collect();
        entries.sort_by(|a, b| (&a.key, &a.target_path).cmp(&(&b.key, &b.target_path)));
        set_header(resp, name, &entries);
    }
}

/// Parses and validates both wrapper headers before the content write.
///
/// A header defect refuses the request before anything is written. The lists then
/// travel with the write and are stored in its transaction, since they target the
/// version it mints. They are no part of that version: a tag does "not cause
/// re-versioning of the content" (RM common `master07-tags.adoc`).
///
/// # Errors
/// [`openehr_its::rest::runtime::ApiError::BadRequest`] for a malformed header
/// entry; [`openehr_its::rest::runtime::ApiError::Unprocessable`] for an entry
/// that breaks an RM `ITEM_TAG` invariant, or a header with one tag twice.
pub(crate) fn pending(headers: &HeaderMap) -> Result<HeaderTags, RestError> {
    // `None` = header absent (leave tags intact); `Some(empty)` = empty header
    // value (clear all tags) — the parse helper draws the distinction.
    Ok(HeaderTags {
        object: validated_entries(parse_item_tag_header(headers, H_ITEM_TAG)?, H_ITEM_TAG)?,
        version: validated_entries(
            parse_item_tag_header(headers, H_VERSION_ITEM_TAG)?,
            H_VERSION_ITEM_TAG,
        )?,
    })
}

/// Turns one header's parsed entries into the write DTOs, refusing any entry the
/// RM `ITEM_TAG` invariants reject
/// ([`crate::overview::item_tag_header::validate_item_tag_entries`] — the one judgement
/// every tag family shares), and a list that holds one tag twice.
fn validated_entries(
    entries: Option<Vec<ItemTagHeaderEntry>>,
    name: &str,
) -> Result<Option<Vec<UpdateItemTag>>, RestError> {
    let Some(entries) = entries else {
        return Ok(None);
    };
    validate_item_tag_entries(&entries, name)?;
    let tags: Vec<UpdateItemTag> = entries
        .into_iter()
        .map(|entry| UpdateItemTag {
            key: entry.key,
            value: entry.value,
            target_path: entry.target_path,
        })
        .collect();
    refuse_repeated_tag(&tags)?;
    Ok(Some(tags))
}

/// Replaces one target's `ITEM_TAG` list through the service seam its resource
/// family owns, with `if_match` only over the list it names.
async fn write(
    state: &AppState,
    target: TagTarget,
    uid: String,
    tags: Vec<UpdateItemTag>,
    if_match: Option<&str>,
) -> Result<Vec<ItemTag>, RestError> {
    let uid = parse_uid_based_id(&uid)?;
    Ok(match target {
        TagTarget::EhrContent {
            ehr_id,
            target_type,
        } => {
            state
                .backend()
                .target_tags_replace(ehr_id, uid, target_type, tags, if_match)
                .await?
        }
        TagTarget::Party(kind) => {
            state
                .backend()
                .party_tags_update(kind, uid, tags, if_match)
                .await?
        }
    })
}

/// Answers a dedicated `ITEM_TAG` read of one target: `200` with its list, and
/// the state of the list as the `ETag` a later update may name in `If-Match`.
pub(crate) fn listed(headers: &HeaderMap, tags: &[ItemTag]) -> Response {
    let mut resp = crate::negotiate::body::respond(
        headers,
        StatusCode::OK,
        &openehr_its::json::to_canonical_value(&tags),
    );
    if resp.status() == StatusCode::OK {
        crate::negotiate::resource::set_etag(&mut resp, &tags_state(tags));
    }
    resp
}

/// Answers a dedicated `ITEM_TAG` update operation (`composition_tags_update`,
/// `ehr_status_tags_update`, `{kind}_tags_update`): decodes the list body,
/// replaces the target's list through [`write()`], and answers `200` with the
/// stored list on `Prefer: return=representation`, `204` when `Prefer` is
/// missing or `return=minimal` (overview §Prefer, `person_tags_update.yaml`).
/// The answer carries the new list's `ETag`.
///
/// NOTE: `person_tags_update.yaml` names no `If-Match`, and ITS-REST 1.1.0 overview, "If-Match and
/// accidental overwrites", asks a service to honour one it receives; without it the write is unconditional.
///
/// # Errors
/// The body rejections [`crate::overview::negotiate::decode::typed_json`]
/// states, a `400` for a malformed `uid`, a `412` for an `If-Match` that does
/// not name the stored list, and the service refusals.
pub(crate) async fn replace(
    state: &AppState,
    target: TagTarget,
    uid: String,
    parts: &RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    // NOTE: `Accept_canonical.yaml` lists XML for this operation, and the `204` of
    // `return=minimal` negotiates nothing, so only an answer with a body is judged.
    if prefers(h, Preference::Representation) || prefers(h, Preference::Identifier) {
        crate::negotiate::require_acceptable(h, &[crate::negotiate::WireFormat::CanonicalJson])?;
    }
    let body = crate::overview::negotiate::decode::typed_json(h, &parts.body, "JSON array body")?;
    let if_match = crate::overview::version_id::if_match(h)?;
    let tags = write(state, target, uid, body, if_match.as_deref()).await?;
    let mut resp = crate::overview::negotiate::prefer::write_collection(
        h,
        StatusCode::NO_CONTENT,
        StatusCode::OK,
        &openehr_its::json::to_canonical_value(&tags),
    )
    .await;
    crate::negotiate::resource::set_etag(&mut resp, &tags_state(&tags));
    Ok(resp)
}

/// Echoes stored `ITEM_TAG` lists onto a response: "Servers MAY include the
/// `openehr-item-tag` or `openehr-version-item-tag` header in responses to
/// confirm the actual list of `ITEM_TAGs` stored on the server side"
/// (`Requests_and_responses.md` §Usage in Responses), which the same section
/// extends to `GET` ("the server MAY also add these headers to the response").
///
/// A list that cannot be rendered as an HTTP field value — a tag carrying a
/// control character, which nothing in the RM bars from a key — omits the header
/// entirely rather than emitting an empty one: an empty `openehr-item-tag` is
/// the release's "remove all `ITEM_TAGs`" instruction (§Usage in Requests), so
/// echoing one would tell a mirroring client to wipe the collection this
/// response just confirmed. The echo is a MAY, so declining is always available.
pub(crate) fn echo(resp: &mut Response, object: Option<&[ItemTag]>, version: Option<&[ItemTag]>) {
    for (name, tags) in [(H_ITEM_TAG, object), (H_VERSION_ITEM_TAG, version)] {
        let Some(tags) = tags else {
            continue;
        };
        let entries: Vec<ItemTagHeaderEntry> = tags.iter().map(item_tag_to_header_entry).collect();
        set_header(resp, name, &entries);
    }
}

/// Sets the wrapper header `name` to `entries`, or leaves it out when they are
/// none or no header value can carry them ([`emit_item_tag_header`]).
fn set_header(resp: &mut Response, name: &'static str, entries: &[ItemTagHeaderEntry]) {
    if let Some(value) = emit_item_tag_header(entries) {
        resp.headers_mut()
            .insert(HeaderName::from_static(name), value);
    }
}
