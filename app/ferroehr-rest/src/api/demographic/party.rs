// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The per-kind party CRUD operations (`{kind}_{create,get,update,delete}`).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the handler carries the canonical fragment the \
              negotiate seam produced once (stored-content serving / commit interior)"
)]

use axum::response::Response;
use http::{HeaderMap, StatusCode};

use openehr_its::rest::generated::demographic::{
    AgentCreateParams, AgentDeleteParams, AgentGetParams, AgentUpdateParams,
};
use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::{Agent, Group, Organisation, Person, Role};

use ferroehr::service::demographic::reverse::ReverseRelationships;
use ferroehr::versioning::object_version_id::parse_uid_based_id;

use super::party_body::decode_party_body;
use crate::api::RequestParts;
use crate::api::item_tags;
use crate::negotiate;
use crate::overview::error::RestError;
use crate::overview::negotiate::resource::Tree;
use crate::state::AppState;
use ferroehr::error::ServiceError;
use ferroehr::ids::VoId;
use ferroehr::service::demographic::source::SourceRelationships;
use ferroehr::service::demographic::types::PartyKind;
use ferroehr::service::response::{RawServiceResponse, ResourceMeta, ServiceResponse};

/// The `create` operation.
pub(crate) async fn create(
    state: AppState,
    kind: PartyKind,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let base = state.config().api.base_path.clone();
    // Demographic PARTY types are not templated → no Simplified-Formats
    // mapping; reject a simplified Content-Type/Accept uniformly.
    crate::formats::dispatch::guard_non_templated(h)?;
    // All per-kind `*CreateParams` are field-identical; reuse one.
    let _p = parts.decode(AgentCreateParams::from_request, AgentCreateParams::PARAMS)?;
    let body = decode_party_body(kind, h, &parts.body, state.config().spec_profile)?;
    let pending_tags = item_tags::pending(h)?;
    let resp = state
        .backend()
        .party_create(
            kind,
            crate::overview::committal::write_request(
                h,
                ferroehr::versioning::committer::request_committer(state.config().api.system_id()),
                body,
                None,
            )?,
        )
        .await?;
    // The party must exist first (`item_tag.target_vo_id` FK), so the
    // request-header tags are persisted after the create.
    let statuses = (StatusCode::CREATED, StatusCode::CREATED);
    respond_written(&state, kind, h, &base, statuses, pending_tags, resp).await
}

/// Persists the request-header tags of a committed create or update, adds the
/// stable-profile `reverse_relationships` to its representation and renders
/// the write response with the minimal and representation `statuses`.
///
/// The party is stored, so a representation whose relationships cannot be read
/// is left out ([`negotiate::prefer::stored`]).
///
/// # Errors
/// The tag write failures.
async fn respond_written(
    state: &AppState,
    kind: PartyKind,
    h: &HeaderMap,
    base: &str,
    statuses: (StatusCode, StatusCode),
    pending_tags: item_tags::PendingItemTags,
    mut resp: ServiceResponse,
) -> Result<Response, RestError> {
    persist_request_tags(state, kind, pending_tags, &mut resp).await?;
    let disclosed = async {
        let served = written_reverse_relationships(state, h, &mut resp).await?;
        let held = written_relationships(state, h, &mut resp).await?;
        Ok::<_, RestError>((served, held))
    }
    .await;
    let (h, disclosed) = negotiate::prefer::stored(h, Some(disclosed));
    let (served, held) = disclosed.unwrap_or_default();
    let mut out = write_party(state, kind, &h, base, statuses, &resp);
    super::set_item_tag_headers(&mut out, &resp);
    super::source::audit(&mut out, served, held);
    Ok(out)
}

/// The `update` operation.
pub(crate) async fn update(
    state: AppState,
    kind: PartyKind,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let base = state.config().api.base_path.clone();
    // Demographic PARTY types are not templated → no Simplified-Formats
    // mapping; reject a simplified Content-Type/Accept uniformly.
    crate::formats::dispatch::guard_non_templated(h)?;
    let p = parts.decode(AgentUpdateParams::from_request, AgentUpdateParams::PARAMS)?;
    let body = decode_party_body(kind, h, &parts.body, state.config().spec_profile)?;
    // Judged before the commit, so a defective tag refuses the request
    // while nothing is durable.
    let pending_tags = item_tags::pending(h)?;
    let request = crate::overview::committal::write_request(
        h,
        ferroehr::versioning::committer::request_committer(state.config().api.system_id()),
        body,
        None,
    )?;
    let (vo_id, precondition) = super::update_target(&p.uid_based_id, &p.if_match)?;
    match state
        .backend()
        .party_update(kind, vo_id, precondition, request)
        .await
    {
        Ok(resp) => {
            let statuses = (StatusCode::NO_CONTENT, StatusCode::OK);
            respond_written(&state, kind, h, &base, statuses, pending_tags, resp).await
        }
        // person_update.yaml: `If-Match` mismatch → 412 + latest version_uid.
        Err(e) if super::is_precondition(&e) => {
            let meta = state
                .backend()
                .demographic_latest_meta(kind, vo_id)
                .await
                .ok()
                .flatten();
            Ok(negotiate::resource::error_with_meta(
                crate::overview::service_error::api_error(e),
                meta.as_ref(),
                Tree::Demographic,
            ))
        }
        Err(e) => Err(RestError::from(e)),
    }
}

/// Reads a party (`person_get.yaml`): a deleted current version is `204`;
/// its `relationships` show the standalone relationships whose source it is
/// ([`super::source`]), and a stable-profile read carries
/// `reverse_relationships` in canonical JSON and XML alike
/// ([`serves_reverse_relationships`]), both as they stand now, or, for a read
/// of a version by its id or at a time, as they stood at that version's
/// commit ([`pinned_instant`]).
pub(crate) async fn get(
    state: AppState,
    kind: PartyKind,
    parts: RequestParts,
) -> Result<Response, RestError> {
    // Demographic PARTY types are not templated → no Simplified-Formats
    // mapping; reject a simplified Content-Type/Accept uniformly.
    crate::formats::dispatch::guard_non_templated(&parts.headers)?;
    let h = &parts.headers;
    let p = parts.decode(AgentGetParams::from_request, AgentGetParams::PARAMS)?;
    let address = parse_uid_based_id(&p.uid_based_id)?;
    let (vo_id, pinned) = (address.vo_id, p.version_at_time.is_some());
    let pinned = pinned || address.tree().is_some();
    let (resp, held) = state
        .backend()
        .party_get(kind, address, p.version_at_time)
        .await?;
    // A deleted current version → Null body → 204 (like composition_get).
    if resp.body.is_null() {
        return Ok(negotiate::body::empty(StatusCode::NO_CONTENT));
    }
    let profile = state.config().spec_profile;
    let at = pinned_instant(pinned, resp.meta.as_ref());
    let reverse = serves_reverse_relationships(profile, h);
    if !reverse && held.is_empty() {
        // NOTE: a read with nothing to add serves the stored text verbatim for
        // JSON, and reads it straight into the RM type for XML.
        return Ok(read_party_raw(
            kind,
            h,
            resp,
            profile,
            state.precompressed(),
        ));
    }
    let RawServiceResponse { body, meta, .. } = resp;
    let mut resp = ServiceResponse {
        body: body.into_value().map_err(|e| {
            RestError::from(crate::overview::error::internal_fault(
                "re-parse the stored party body",
                &e,
            ))
        })?,
        meta,
    };
    super::source::show(&held, &mut resp.body);
    let served = if reverse {
        add_reverse_relationships(&state, vo_id, at, &mut resp.body).await?
    } else {
        ReverseRelationships::default()
    };
    let mut out = read_party(kind, h, &resp, profile);
    super::source::audit(&mut out, served, held);
    Ok(out)
}

/// One party version a read addressed.
pub(super) struct Addressed {
    /// The party's version container.
    pub(super) vo_id: VoId,
    /// Whether the read named one version, by its id or at a time.
    pub(super) pinned: bool,
    /// The version read.
    pub(super) resp: RawServiceResponse,
}

/// Reads the party version the `uid_based_id` and `version_at_time` of
/// `parts` address, of `kind` or, when `None`, of the kind it is stored as;
/// `None` when that version is a deletion marker.
///
/// # Errors
/// The `400` of a malformed address and the read's own refusals.
pub(super) async fn read_addressed(
    state: &AppState,
    kind: Option<PartyKind>,
    parts: &RequestParts,
) -> Result<Option<Addressed>, RestError> {
    let p = parts.decode(AgentGetParams::from_request, AgentGetParams::PARAMS)?;
    let address = parse_uid_based_id(&p.uid_based_id)?;
    let vo_id = address.vo_id;
    let pinned = address.tree().is_some() || p.version_at_time.is_some();
    let kind = match kind {
        Some(kind) => kind,
        None => state.backend().party_kind(vo_id).await?,
    };
    let (resp, _) = state
        .backend()
        .party_get(kind, address, p.version_at_time)
        .await?;
    Ok((!resp.body.is_null()).then_some(Addressed {
        vo_id,
        pinned,
        resp,
    }))
}

/// The instant a party read serves `reverse_relationships` at: `None`, now,
/// for a read of the current version by its container id, else the commit
/// instant of the version a read by version id or at a time serves.
///
/// No openEHR spec says how the derived list behaves on an old version (RM
/// 1.1.0 `PARTY` §Attributes; SPECRM-124 makes it a function in RM 1.2.0).
/// Pinning a version-addressed read to its version's commit gives every
/// representation of one version, whose `ETag` names that version, one list:
/// our own design (#5473).
pub(super) fn pinned_instant(pinned: bool, meta: Option<&ResourceMeta>) -> Option<jiff::Timestamp> {
    if !pinned {
        return None;
    }
    meta.and_then(|meta| meta.last_modified)
}

/// Adds the `reverse_relationships` of the party `vo_id`, as they stood at
/// `at` (now when `None`), to the canonical `body` of one of its versions, and
/// returns what the references disclose, its references taken; a party no
/// relationship targets gets no member, the RM 1.1.0 attribute being `0..1`
/// and never empty (`Reverse_relationships_validity`).
///
/// # Errors
/// The storage failure of the index read.
pub(super) async fn add_reverse_relationships(
    state: &AppState,
    vo_id: VoId,
    at: Option<jiff::Timestamp>,
    body: &mut serde_json::Value,
) -> Result<ReverseRelationships, RestError> {
    let mut reverse = state
        .backend()
        .party_reverse_relationships(vo_id, at)
        .await?;
    if reverse.references.is_empty() {
        return Ok(reverse);
    }
    let serde_json::Value::Object(map) = body else {
        return Ok(ReverseRelationships::default());
    };
    map.insert(
        "reverse_relationships".to_owned(),
        serde_json::Value::Array(std::mem::take(&mut reverse.references)),
    );
    Ok(reverse)
}

/// Records what the references `served` disclosed on the response `out`:
/// the references name each source's container and relationship, so each
/// source gets its own access record beside the addressed party's, and each
/// subject a listed care relationship reveals gets the access record a read
/// of the care relationship resources writes.
pub(super) fn audit_served(out: &mut Response, served: ReverseRelationships) {
    super::care_relationship::audit_revealed(out, served.revealed);
    crate::system_log::served::AuditServedParties::add(out, served.sources);
}

/// Adds `reverse_relationships` to the representation a stable-profile
/// create or update returns, as they stood at the commit it made, so the
/// written document is the one a read of that version serves.
///
/// # Errors
/// The storage failure of the index read.
async fn written_reverse_relationships(
    state: &AppState,
    h: &HeaderMap,
    resp: &mut ServiceResponse,
) -> Result<ReverseRelationships, RestError> {
    let representation =
        negotiate::prefer::prefers(h, negotiate::prefer::Preference::Representation);
    if !representation || !serves_reverse_relationships(state.config().spec_profile, h) {
        return Ok(ReverseRelationships::default());
    }
    let Some(meta) = resp.meta.as_ref() else {
        return Ok(ReverseRelationships::default());
    };
    let vo_id = parse_uid_based_id(&meta.uid)?.vo_id;
    let at = pinned_instant(true, Some(meta));
    add_reverse_relationships(state, vo_id, at, &mut resp.body).await
}

/// Adds to the representation a create or update returns the standalone
/// relationships whose source the party is, as they stood at the commit it
/// made, so the written document is the one a read of that version serves.
///
/// # Errors
/// The read's own refusals.
async fn written_relationships(
    state: &AppState,
    h: &HeaderMap,
    resp: &mut ServiceResponse,
) -> Result<SourceRelationships, RestError> {
    let representation =
        negotiate::prefer::prefers(h, negotiate::prefer::Preference::Representation);
    let Some(meta) = resp.meta.as_ref().filter(|_| representation) else {
        return Ok(SourceRelationships::default());
    };
    let vo_id = parse_uid_based_id(&meta.uid)?.vo_id;
    let at = pinned_instant(true, Some(meta));
    super::source::hold(state, vo_id, at, &mut resp.body).await
}

/// Stores the `ITEM_TAG` lists the wrapper headers asked for on the just-written
/// party, and hands the stored lists to the response metadata seam.
///
/// # Errors
/// Whatever the shared write refuses: a server-fault version uid, or a storage
/// failure.
async fn persist_request_tags(
    state: &AppState,
    kind: PartyKind,
    pending: item_tags::PendingItemTags,
    resp: &mut ServiceResponse,
) -> Result<(), RestError> {
    if pending.is_empty() {
        return Ok(());
    }
    let Some(version_uid) = resp.meta.as_ref().map(|m| m.uid.clone()) else {
        return Ok(());
    };
    let stored = item_tags::persist(
        state,
        item_tags::TagTarget::Party(kind),
        &version_uid,
        pending,
    )
    .await?;
    if let Some(meta) = resp.meta.as_mut() {
        if let Some(tags) = stored.object {
            meta.item_tags = Some(tags);
        }
        if let Some(tags) = stored.version {
            meta.version_item_tags = Some(tags);
        }
    }
    Ok(())
}

/// Logically deletes a party: `204` plus the deleted version's `ETag`, and no
/// `Location` (overview §"Deprecated headers" deprecates it on `DELETE`).
pub(crate) async fn delete(
    state: AppState,
    kind: PartyKind,
    parts: RequestParts,
) -> Result<Response, RestError> {
    // Demographic PARTY types are not templated → no Simplified-Formats
    // mapping; reject a simplified Content-Type/Accept uniformly.
    crate::formats::dispatch::guard_non_templated(&parts.headers)?;
    let h = &parts.headers;
    // All per-kind delete params are field-identical; reuse one.
    let p = parts.decode(AgentDeleteParams::from_request, AgentDeleteParams::PARAMS)?;
    let request = crate::overview::committal::delete_request(
        h,
        ferroehr::versioning::committer::request_committer(state.config().api.system_id()),
        None,
    )?;
    // NOTE: the preceding version comes from the path `uid_based_id`, so
    // `If-Match` is accepted but never required — overview §"If-Match and
    // accidental overwrites" requires it only when the path lacks it.
    let (vo_id, precondition) = super::delete_target(
        &p.uid_based_id,
        kind.rm_type(),
        crate::overview::version_id::if_match(h)?.as_deref(),
    )?;
    match state
        .backend()
        .party_delete(kind, vo_id, precondition, request)
        .await
    {
        Ok(resp) => {
            let mut out = negotiate::body::empty(StatusCode::NO_CONTENT);
            if let Some(meta) = resp.meta.as_ref() {
                negotiate::resource::set_versioning_headers(&mut out, meta, Tree::Demographic);
            }
            Ok(out)
        }
        // 409_PERSON_with_uid_based_id: the supplied uid is not the latest.
        Err(e @ ServiceError::VersionConflict(_)) => {
            let meta = state
                .backend()
                .demographic_latest_meta(kind, vo_id)
                .await
                .ok()
                .flatten();
            Ok(negotiate::resource::error_with_meta(
                ApiError::Conflict(e.message()),
                meta.as_ref(),
                Tree::Demographic,
            ))
        }
        Err(e) => Err(RestError::from(e)),
    }
}

/// Whether a party read carries `PARTY.reverse_relationships`: under the
/// stable profile, whose RM 1.1.0 declares the attribute (`…demographic.party.adoc`
/// 1.1.0 §Attributes), in either canonical representation.
///
/// RM 1.2.0 turns the attribute into a function (SPECRM-124), so a
/// development-profile read leaves it out.
fn serves_reverse_relationships(
    profile: ferroehr::config::profile::SpecProfile,
    h: &HeaderMap,
) -> bool {
    profile == ferroehr::config::profile::SpecProfile::Stable
        && negotiate::resolve_accept(
            h,
            negotiate::CANONICAL,
            negotiate::WireFormat::CanonicalJson,
        )
        .is_some()
}

/// Renders a party body in the negotiated representation, re-typed for XML
/// through the development RM generation.
fn respond_party(
    kind: PartyKind,
    h: &HeaderMap,
    status: StatusCode,
    body: &serde_json::Value,
) -> Response {
    let root = openehr_its::xml::LOCATABLE_ROOT;
    match kind {
        PartyKind::Agent => negotiate::body::respond_rm::<Agent>(h, status, body, root),
        PartyKind::Group => negotiate::body::respond_rm::<Group>(h, status, body, root),
        PartyKind::Organisation => {
            negotiate::body::respond_rm::<Organisation>(h, status, body, root)
        }
        PartyKind::Person => negotiate::body::respond_rm::<Person>(h, status, body, root),
        PartyKind::Role => negotiate::body::respond_rm::<Role>(h, status, body, root),
    }
}

/// Renders a stable-profile party read, re-typed for XML through the RM 1.1.0
/// generation, whose `PARTY` declares the `reverse_relationships` element the
/// ITS-XML RM Release-1.1.0 `Demographic.xsd` carries.
fn respond_released_party(
    kind: PartyKind,
    h: &HeaderMap,
    ok: StatusCode,
    body: &serde_json::Value,
) -> Response {
    use openehr_rm::v1_1::demographic::{agent, group, organisation, person, role};
    let root = openehr_its::xml::LOCATABLE_ROOT;
    match kind {
        PartyKind::Agent => negotiate::body::respond_rm::<agent::Agent>(h, ok, body, root),
        PartyKind::Group => negotiate::body::respond_rm::<group::Group>(h, ok, body, root),
        PartyKind::Organisation => {
            negotiate::body::respond_rm::<organisation::Organisation>(h, ok, body, root)
        }
        PartyKind::Person => negotiate::body::respond_rm::<person::Person>(h, ok, body, root),
        PartyKind::Role => negotiate::body::respond_rm::<role::Role>(h, ok, body, root),
    }
}

/// Builds a create/update response honouring `Prefer` and setting the
/// demographic `ETag`/`Last-Modified` plus the `Location` of the committed
/// version (overview §Location, §"Prefer minimal…").
fn write_party(
    state: &AppState,
    kind: PartyKind,
    h: &HeaderMap,
    base: &str,
    (minimal_status, repr_status): (StatusCode, StatusCode),
    resp: &ServiceResponse,
) -> Response {
    let stable = state.config().spec_profile == ferroehr::config::profile::SpecProfile::Stable;
    let mut out = negotiate::prefer::write_negotiated(
        h,
        minimal_status,
        repr_status,
        resp.meta.as_ref().map(|m| m.uid.as_str()),
        |status| {
            if stable {
                respond_released_party(kind, h, status, &resp.body)
            } else {
                respond_party(kind, h, status, &resp.body)
            }
        },
    );
    if let Some(meta) = resp.meta.as_ref() {
        negotiate::resource::set_resource_headers(
            &mut out,
            base,
            Tree::Demographic,
            Some(kind.segment()),
            meta,
        );
    }
    out
}

/// Serves a `200 OK` read of a party with the demographic `ETag`/`Last-Modified`
/// and `ITEM_TAG` response headers (`person_get.yaml`), in the RM generation
/// the active profile serves.
///
/// No `Location`: it "MUST NOT be used to indicate an alternate representation
/// of an existing resource" (overview §Location).
/// [`read_party`] over a read body that may still be the stored text
/// ([`negotiate::body::respond_read`]).
fn read_party_raw(
    kind: PartyKind,
    h: &HeaderMap,
    resp: RawServiceResponse,
    profile: ferroehr::config::profile::SpecProfile,
    served: negotiate::coding::Precompressed,
) -> Response {
    use openehr_rm::v1_1::demographic::{agent, group, organisation, person, role};
    let root = openehr_its::xml::LOCATABLE_ROOT;
    let ok = StatusCode::OK;
    let RawServiceResponse { body, meta, .. } = resp;
    let mut out = match (
        profile == ferroehr::config::profile::SpecProfile::Stable,
        kind,
    ) {
        (true, PartyKind::Agent) => {
            negotiate::body::respond_read::<agent::Agent>(h, ok, (body, served), root)
        }
        (true, PartyKind::Group) => {
            negotiate::body::respond_read::<group::Group>(h, ok, (body, served), root)
        }
        (true, PartyKind::Organisation) => {
            negotiate::body::respond_read::<organisation::Organisation>(h, ok, (body, served), root)
        }
        (true, PartyKind::Person) => {
            negotiate::body::respond_read::<person::Person>(h, ok, (body, served), root)
        }
        (true, PartyKind::Role) => {
            negotiate::body::respond_read::<role::Role>(h, ok, (body, served), root)
        }
        (false, PartyKind::Agent) => {
            negotiate::body::respond_read::<Agent>(h, ok, (body, served), root)
        }
        (false, PartyKind::Group) => {
            negotiate::body::respond_read::<Group>(h, ok, (body, served), root)
        }
        (false, PartyKind::Organisation) => {
            negotiate::body::respond_read::<Organisation>(h, ok, (body, served), root)
        }
        (false, PartyKind::Person) => {
            negotiate::body::respond_read::<Person>(h, ok, (body, served), root)
        }
        (false, PartyKind::Role) => {
            negotiate::body::respond_read::<Role>(h, ok, (body, served), root)
        }
    };
    if let Some(meta) = meta.as_ref() {
        negotiate::resource::set_versioning_headers(&mut out, meta, Tree::Demographic);
        item_tags::echo(
            &mut out,
            meta.item_tags.as_deref(),
            meta.version_item_tags.as_deref(),
        );
    }
    out
}

fn read_party(
    kind: PartyKind,
    h: &HeaderMap,
    resp: &ServiceResponse,
    profile: ferroehr::config::profile::SpecProfile,
) -> Response {
    let mut out = if profile == ferroehr::config::profile::SpecProfile::Stable {
        respond_released_party(kind, h, StatusCode::OK, &resp.body)
    } else {
        respond_party(kind, h, StatusCode::OK, &resp.body)
    };
    if let Some(meta) = resp.meta.as_ref() {
        negotiate::resource::set_versioning_headers(&mut out, meta, Tree::Demographic);
    }
    super::set_item_tag_headers(&mut out, resp);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read that lists a source party and a care relationship whose subject
    /// has no EHR records both parties, and the EHR of a second subject (#7232).
    #[test]
    fn a_read_revealing_a_person_and_serving_a_source_records_both() {
        use ferroehr::ids::EhrId;
        use ferroehr::service::demographic::care_relationship::Revealed;

        use crate::system_log::served::{AuditServedEhrs, AuditServedParties};

        let person = uuid::Uuid::from_u128(1);
        let ehr = EhrId(uuid::Uuid::from_u128(2));
        let mut out = Response::new(axum::body::Body::empty());
        audit_served(
            &mut out,
            ReverseRelationships {
                sources: vec!["source::ferroehr".to_owned()],
                revealed: Revealed {
                    ehrs: vec![(ehr, 1)],
                    persons: vec![person],
                },
                ..ReverseRelationships::default()
            },
        );
        let parties = out
            .extensions()
            .get::<AuditServedParties>()
            .expect("the served parties");
        assert_eq!(
            parties.parties(),
            [person.to_string(), "source::ferroehr".to_owned()]
        );
        let ehrs = out
            .extensions()
            .get::<AuditServedEhrs>()
            .expect("the served EHRs");
        assert_eq!(ehrs.served(), [(ehr.0.to_string(), 1)]);
    }
}
