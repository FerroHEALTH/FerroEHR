// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `VERSIONED_PARTY` reads — `operations/versioned_party_get.yaml`,
//! `versioned_party_revision_history.yaml`,
//! `versioned_party_version_get_at_time.yaml`,
//! `versioned_party_version_get_by_id.yaml`. Canonical content negotiation
//! (`Accept_canonical`/`ContentType_canonical`).
//!
//! Each read serves its RM class in canonical JSON or in the XML of its ITS-XML
//! type (`Resources.md` §XML Format).
//!
//! Every read here is a `GET` on a `VERSION` / `VERSIONED_OBJECT` resource, so
//! each carries the weak `ETag` (and `Last-Modified` where the served body
//! exposes a commit audit) the ITS-REST overview
//! `Requests_and_responses.md` §"`ETag` and Last-Modified" asks for — and NO
//! `Location`, which §Location restricts to creation/redirect responses and
//! §"Deprecated headers" deprecates on `GET`.

use axum::response::Response;

use openehr_its::rest::generated::demographic::{
    VersionedPartyGetParams, VersionedPartyVersionGetAtTimeParams,
    VersionedPartyVersionGetByIdParams,
};

use openehr_rm::prelude::{Party, RevisionHistory, Version, VersionedParty};

use ferroehr::config::profile::SpecProfile;
use ferroehr::ids::VoId;
use ferroehr::service::demographic::reverse::ReverseRelationships;
use ferroehr::service::demographic::source::SourceRelationships;
use ferroehr::versioning::object_version_id::parse_version_uid;

use crate::api::RequestParts;
use crate::api::ehr::{REVISION_HISTORY_ROOT_TAG, VERSION_ROOT_TAG, VERSIONED_PARTY_ROOT_TAG};
use crate::overview::error::RestError;
use crate::overview::negotiate::body::respond_rm;
use crate::state::AppState;

/// The `versioned_party_get` operation.
pub(crate) async fn get(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let h = &parts.headers;
    let p = parts.decode(
        VersionedPartyGetParams::from_request,
        VersionedPartyGetParams::PARAMS,
    )?;
    let resp = state
        .backend()
        .versioned_party_get(super::object_of(&p.versioned_object_uid)?)
        .await?;
    // ETag from VERSIONED_OBJECT.uid.value and Last-Modified from the
    // newest version's commit instant, both via the service metadata
    // seam (overview §"ETag and Last-Modified": VERSIONED_OBJECT is
    // named outright; the instant is the version spine's, never
    // scraped from the container body, which exposes no commit
    // audit — the EHR-side container reads' pattern).
    Ok(super::respond_versioned(h, &resp, |h, status, value| {
        respond_rm::<VersionedParty>(h, status, value, VERSIONED_PARTY_ROOT_TAG)
    }))
}

/// The `versioned_party_revision_history` operation.
pub(crate) async fn revision_history(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let p = parts.decode(
        VersionedPartyGetParams::from_request,
        VersionedPartyGetParams::PARAMS,
    )?;
    let vo = p.versioned_object_uid.clone();
    let resp = state
        .backend()
        .versioned_party_revision_history(super::object_of(&vo)?)
        .await?;
    // ETag from the addressed VERSIONED_OBJECT (a REVISION_HISTORY has
    // no uid of its own); Last-Modified from the most recent item.
    Ok(super::read_versioned(
        h,
        &vo,
        &resp.body,
        |h, status, value| {
            respond_rm::<RevisionHistory>(h, status, value, REVISION_HISTORY_ROOT_TAG)
        },
    ))
}

/// The `versioned_party_version_get_at_time` operation.
pub(crate) async fn version_get_at_time(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let p = parts.decode(
        VersionedPartyVersionGetAtTimeParams::from_request,
        VersionedPartyVersionGetAtTimeParams::PARAMS,
    )?;
    // 200_VERSION_at_time analogue: the served VERSION's ETag +
    // Last-Modified (its commit instant rides the response metadata).
    let vo_id = super::object_of(&p.versioned_object_uid)?;
    let mut resp = state
        .backend()
        .versioned_party_version_get_at_time(vo_id, p.version_at_time)
        .await?;
    let held = version_relationships(&state, vo_id, &mut resp.body).await?;
    let served = version_reverse_relationships(&state, vo_id, &mut resp.body).await?;
    let mut out = super::respond_versioned(h, &resp, version_render(&state));
    super::source::audit(&mut out, served, held);
    Ok(out)
}

/// The `versioned_party_version_get_by_id` operation.
pub(crate) async fn version_get_by_id(
    state: AppState,
    parts: RequestParts,
) -> Result<Response, RestError> {
    let h = &parts.headers;
    let p = parts.decode(
        VersionedPartyVersionGetByIdParams::from_request,
        VersionedPartyVersionGetByIdParams::PARAMS,
    )?;
    let version = parse_version_uid(&p.version_uid)?.1;
    let vo = p.versioned_object_uid;
    let vo_id = super::object_of(&vo)?;
    let mut resp = state
        .backend()
        .versioned_party_version_get_by_id(vo_id, version)
        .await?;
    let held = version_relationships(&state, vo_id, &mut resp.body).await?;
    let served = version_reverse_relationships(&state, vo_id, &mut resp.body).await?;
    // ETag from VERSION.uid.value; Last-Modified from the served
    // ORIGINAL_VERSION's commit_audit.time_committed.
    let mut out = super::read_versioned(h, &vo, &resp.body, version_render(&state));
    super::source::audit(&mut out, served, held);
    Ok(out)
}

/// Adds to the `data` of the `VERSION<PARTY>` `version` the standalone
/// relationships whose source the party is, as they stood at its commit: the
/// relationships a read of that version by its id shows (#7190).
///
/// # Errors
/// The read's own refusals.
async fn version_relationships(
    state: &AppState,
    vo_id: VoId,
    version: &mut serde_json::Value,
) -> Result<SourceRelationships, RestError> {
    let at = super::commit_time(version);
    let Some(data) = version.get_mut("data").filter(|data| data.is_object()) else {
        return Ok(SourceRelationships::default());
    };
    super::source::hold(state, vo_id, at, data).await
}

/// Adds `reverse_relationships` to the `data` of a stable-profile
/// `VERSION<PARTY>` `version`, as they stood at its commit: the PARTY a
/// `VERSION` carries is the RM 1.1.0 class (ITS-REST `VersionOfParty.yaml`),
/// whose attribute it is, and the list is the one a read of that version by
/// its id serves (#5473). Returns what its references disclose.
///
/// # Errors
/// The storage failure of the index read.
async fn version_reverse_relationships(
    state: &AppState,
    vo_id: VoId,
    version: &mut serde_json::Value,
) -> Result<ReverseRelationships, RestError> {
    if state.config().spec_profile != SpecProfile::Stable {
        return Ok(ReverseRelationships::default());
    }
    let at = super::commit_time(version);
    match version.get_mut("data") {
        Some(data) if data.is_object() => {
            super::party::add_reverse_relationships(state, vo_id, at, data).await
        }
        _ => Ok(ReverseRelationships::default()),
    }
}

/// How a `VERSION<PARTY>` read renders: re-typed for XML through the RM
/// generation the active profile serves, so a stable-profile version keeps
/// the `reverse_relationships` element of the RM 1.1.0 `PARTY` the ITS-XML
/// RM Release-1.1.0 `Demographic.xsd` carries.
fn version_render(state: &AppState) -> super::Render {
    use openehr_rm::v1_1::{common::change_control::version, demographic::party};
    if state.config().spec_profile == SpecProfile::Stable {
        |h, status, value| {
            respond_rm::<version::Version<party::Party>>(h, status, value, VERSION_ROOT_TAG)
        }
    } else {
        |h, status, value| respond_rm::<Version<Party>>(h, status, value, VERSION_ROOT_TAG)
    }
}
