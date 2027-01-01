// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What whoever sets a mark on a document that was moved to another record is told (#8907).
//!
//! The administrator's own operations are judged by no access directive, so the caller is
//! judged here as for a read of the record the copy is in. No openEHR spec governs it: our
//! own design.

use axum::response::Response;
use ferroehr::error::{ErrorChain, ServiceError};
use ferroehr::ids::EhrId;
use ferroehr::storage::marked_after_move::Copied;
use http::StatusCode;

use crate::api::access_reach::reads_records;
use crate::extensions::access::caller::request_access;
use crate::negotiate;
use crate::state::AppState;

/// The read whose verdict decides whether the copy is named.
const READS_THE_RECORD: &str = "ehr_get_by_id";

/// The `204` of a mark on one document, which says when that was `copied` to another record.
///
/// The act is committed by now. A check that does not answer leaves the copy out, where an
/// error would have the caller repeat the act.
pub(super) async fn marked(state: &AppState, copied: Option<Copied>) -> Response {
    let mut resp = negotiate::body::empty(StatusCode::NO_CONTENT);
    if let Some(copied) = copied {
        let open = opens(state, copied.ehr_id).await.unwrap_or_else(|error| {
            tracing::warn!(
                error = %ErrorChain::new(&error),
                "whether a caller may read the record a document was moved to could not be \
                 judged, so they are told of the move alone"
            );
            false
        });
        let version = open.then_some(copied.version_uid.as_str());
        negotiate::notices::set_document_moved(&mut resp, version);
    }
    resp
}

/// Whether the caller may read the record `ehr_id`: by their role and scopes, and by the
/// verdict of the access evaluator on it.
async fn opens(state: &AppState, ehr_id: EhrId) -> Result<bool, ServiceError> {
    if !reads_records(state) {
        return Ok(false);
    }
    let Some(access) = request_access(state, READS_THE_RECORD)? else {
        return Ok(false);
    };
    state.backend().ehr_opens_to(&access, ehr_id).await
}
