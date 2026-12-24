// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The notices of a COMPOSITION version: what its commit accepted without
//! anyone checking it. No openEHR spec governs them: our own design (#8189).

use axum::response::Response;
use ferroehr::versioning::notice::Notice;
use http::StatusCode;
use openehr_its::rest::runtime::ApiError;
use serde::Serialize;

use crate::api::RequestParts;
use crate::negotiate;
use crate::overview::error::RestError;
use crate::overview::negotiate::resource::Tree;
use crate::overview::version_id::{parse_ehr_id, parse_version_uid};
use crate::state::AppState;

/// What a commit accepted without anyone checking it, for one version.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct Notices {
    /// The version the notices are of.
    version_uid: String,
    /// The notices, empty for a version without any.
    #[schema(value_type = Vec<Object>)]
    notices: Vec<Notice>,
}

/// `composition_notices` — what the commit of one version accepted without
/// anyone checking it. Our own extension.
///
/// # Errors
/// The parameter rejections, and those of the read of the version itself.
pub(crate) async fn notices(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let named = |name: &str| {
        parts.path.get(name).ok_or_else(|| {
            RestError::from(ApiError::BadRequest(format!(
                "missing path parameter '{name}'"
            )))
        })
    };
    let ehr_id = parse_ehr_id(named("ehr_id")?)?;
    let version_uid = parse_version_uid(named("uid_based_id")?)?;
    let served = Notices {
        version_uid: version_uid.value().to_owned(),
        notices: Vec::new(),
    };
    let (notices, meta) = state
        .backend()
        .composition_notices(ehr_id, version_uid)
        .await?;
    let mut out = negotiate::body::respond(
        &parts.headers,
        StatusCode::OK,
        &Notices { notices, ..served },
    );
    if let Some(meta) = &meta {
        negotiate::resource::set_versioning_headers(&mut out, meta, Tree::Ehr);
    }
    Ok(out)
}
