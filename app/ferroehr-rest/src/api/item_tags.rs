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

use openehr_base::prelude::ObjectVersionId;
use openehr_its::rest::generated::common::UpdateItemTag;
use openehr_rm::prelude::ItemTag;

use ferroehr::ids::EhrId;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::ehr::tags::{refuse_repeated_tag, tags_state};

use ferroehr::versioning::object_version_id::parse_uid_based_id;

use crate::api::RequestParts;
use crate::overview::error::RestError;
use crate::overview::item_tag_header::{
    H_ITEM_TAG, H_VERSION_ITEM_TAG, ItemTagHeaderEntry, emit_item_tag_header,
    item_tag_to_header_entry, parse_item_tag_header, validate_item_tag_entries,
};
use crate::state::AppState;

/// The resource family a wrapper-header write addresses, and with it the
/// service seam that stores the tags.
///
/// The spec names the wrapper's targets as "change-controlled resources
/// (e.g. `COMPOSITION`, `EHR_STATUS`, `FOLDER`, etc.)"
/// (`Requests_and_responses.md` §"openehr-item-tag and
/// openehr-version-item-tag"); a demographic PARTY is change-controlled the same
/// way and reaches its tags through the demographic service seam.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TagTarget {
    /// Change-controlled EHR content, named by its RM type
    /// (`COMPOSITION`/`EHR_STATUS`/`FOLDER`) within one EHR.
    EhrContent {
        /// The EHR that owns the tagged content.
        ehr_id: EhrId,
        /// The RM type name of the tagged content.
        target_type: &'static str,
    },
    /// A demographic PARTY of one kind.
    Party(PartyKind),
}

/// The `ITEM_TAG` lists a request's wrapper headers ask for, parsed and
/// invariant-checked **before** any content is committed.
///
/// `None` per field = the request carried no such header, so that collection is
/// left untouched; `Some(list)` = the list to write (empty = the release's
/// clear-all form).
#[derive(Debug, Default)]
pub(crate) struct PendingItemTags {
    /// What `openehr-item-tag` asks to store on the `VERSIONED_OBJECT`.
    object: Option<Vec<UpdateItemTag>>,
    /// What `openehr-version-item-tag` asks to store on the committed VERSION.
    version: Option<Vec<UpdateItemTag>>,
}

impl PendingItemTags {
    /// Returns `true` when the request carried neither wrapper header, so no
    /// collection is written and no target has to be resolved.
    pub(crate) fn is_empty(&self) -> bool {
        self.object.is_none() && self.version.is_none()
    }
}

/// The `ITEM_TAG` collections a wrapper-header write stored, kept one per header
/// because `openehr-item-tag` and `openehr-version-item-tag` "apply to"
/// different targets — a `VERSIONED_OBJECT` and a specific VERSION within it
/// (`Requests_and_responses.md` §"openehr-item-tag and
/// openehr-version-item-tag"). `None` = the request carried no such header, so
/// that target was not written and nothing is echoed for it; `Some(list)` = the
/// list now stored on that target (empty confirms a clear).
#[derive(Debug, Default)]
pub(crate) struct StoredItemTags {
    /// The `VERSIONED_OBJECT` container's stored tags (`openehr-item-tag`).
    pub(crate) object: Option<Vec<ItemTag>>,
    /// The committed VERSION's own stored tags (`openehr-version-item-tag`).
    pub(crate) version: Option<Vec<ItemTag>>,
}

impl StoredItemTags {
    /// Echoes both stored collections onto a create/update response.
    pub(crate) fn echo(&self, resp: &mut Response) {
        echo(resp, self.object.as_deref(), self.version.as_deref());
    }
}

/// Parses and validates both wrapper headers before the content write.
///
/// A header defect rejects the request before anything is committed, since
/// failing after the commit would answer 4xx for a VERSION already durable.
///
/// The tag write itself stays after the commit and must: the tags target the
/// version the commit mints, and RM common `master07-tags.adoc` forbids a tag
/// from participating in the content's change control — "they do not cause
/// re-versioning of the content".
///
/// # Errors
/// [`openehr_its::rest::runtime::ApiError::BadRequest`] for a malformed header
/// entry; [`openehr_its::rest::runtime::ApiError::Unprocessable`] for an entry
/// that breaks an RM `ITEM_TAG` invariant, or a header with one tag twice.
pub(crate) fn pending(headers: &HeaderMap) -> Result<PendingItemTags, RestError> {
    // `None` = header absent (leave tags intact); `Some(empty)` = empty header
    // value (clear all tags) — the parse helper draws the distinction.
    Ok(PendingItemTags {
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

/// Applies the `openehr-item-tag` / `openehr-version-item-tag` write-wrapper
/// request headers on a change-controlled write
/// (`Requests_and_responses.md` §"openehr-item-tag and openehr-version-item-tag"
/// §Usage in Requests): the provided tag list **replaces** the target's
/// `ITEM_TAG` list, and "providing an empty value for this header will
/// effectively remove all `ITEM_TAGs` associated with the given target".
///
/// Returns the stored list **per header**, because the two headers address
/// distinct targets ([`StoredItemTags`]); a header the request did not carry
/// leaves its target's tags untouched and echoes nothing. This server supports
/// `ITEM_TAGs`; a server that did not would ignore the headers (spec: "these
/// headers will also be unsupported").
///
/// # Errors
/// [`openehr_its::rest::runtime::ApiError::Internal`] if the just-committed
/// version uid does not parse as an `OBJECT_VERSION_ID`, plus whatever the
/// storage seam refuses.
pub(crate) async fn persist(
    state: &AppState,
    target: TagTarget,
    version_uid: &str,
    pending: PendingItemTags,
) -> Result<StoredItemTags, RestError> {
    let PendingItemTags {
        object: object_tags,
        version: version_tags,
    } = pending;
    // The two wrappers address DISTINCT collections: `openehr-item-tag`
    // replaces the VERSIONED_OBJECT container's tags, `openehr-version-item-tag`
    // the just-committed VERSION's own. An absent header leaves its collection
    // untouched and the two lists are never merged.
    let container_uid = container_uid(version_uid)?;
    let mut stored = StoredItemTags::default();
    if let Some(tags) = object_tags {
        stored.object = Some(write(state, target, container_uid, tags, None).await?);
    }
    if let Some(tags) = version_tags {
        stored.version = Some(write(state, target, version_uid.to_owned(), tags, None).await?);
    }
    Ok(stored)
}

/// The `VERSIONED_OBJECT` id the `openehr-item-tag` header addresses: the
/// `object_id` of the committed `OBJECT_VERSION_ID`, read through the BASE
/// accessor (`base_types` §Functions `object_id`), never a local `::` split.
///
/// # Errors
/// [`openehr_its::rest::runtime::ApiError::Internal`]: the just-committed
/// version uid is server-minted, so a parse failure here is a server fault,
/// never a client one.
fn container_uid(version_uid: &str) -> Result<String, RestError> {
    Ok(ObjectVersionId::new(version_uid)
        .map_err(|e| {
            crate::overview::error::internal_fault(
                "read the committed version uid",
                &format!("{version_uid:?}: {e}"),
            )
        })?
        .object_id()
        .value()
        .into_owned())
}

/// Replaces one target's `ITEM_TAG` list through the service seam its resource
/// family owns, with `if_match` only over the list it names. The wrapper
/// headers pass none: the `If-Match` beside them names the content's version.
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
    let body = crate::overview::negotiate::decode::typed_json(h, &parts.body, "JSON array body")?;
    let if_match = crate::overview::version_id::if_match(h)?;
    let tags = write(state, target, uid, body, if_match.as_deref()).await?;
    let mut resp = crate::overview::negotiate::prefer::write_collection(
        h,
        StatusCode::NO_CONTENT,
        StatusCode::OK,
        &openehr_its::json::to_canonical_value(&tags),
    );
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
        // The empty-collection guard lives in `emit_item_tag_header` itself —
        // one rule for every echo path.
        if let Some(value) = emit_item_tag_header(&entries) {
            resp.headers_mut()
                .insert(HeaderName::from_static(name), value);
        }
    }
}
