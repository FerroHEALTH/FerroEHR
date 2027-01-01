// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What whoever sets a mark on a document that was moved to another record is told (#8907).
//!
//! The administrator's own operations are judged by no access directive, so the caller is
//! judged here as for a read of the record the copy is in. No openEHR spec governs it: our
//! own design.

use axum::response::Response;
use ferroehr::error::{ErrorChain, ServiceError};
use ferroehr::storage::marked_after_move::Copied;
use http::StatusCode;

use crate::api::access_reach::reads_records;
use crate::extensions::access::caller::access_without_reason;
use crate::extensions::access::pep::reads_composition;
use crate::negotiate;
use crate::state::AppState;

/// The read whose verdict decides whether the copy is named.
const READS_THE_COPY: &str = "composition_get";

/// The `204` of a mark on one document, which says when that was `copied` to another record.
///
/// The act is committed by now. A check that does not answer leaves the copy out, where an
/// error would have the caller repeat the act.
pub(super) async fn marked(state: &AppState, copied: Option<Copied>) -> Response {
    let mut resp = negotiate::body::empty(StatusCode::NO_CONTENT);
    if let Some(copied) = copied {
        let open = opens(state, &copied).await.unwrap_or_else(|error| {
            tracing::warn!(
                error = %ErrorChain::new(&error),
                "whether a caller may read the copy of a moved document could not be \
                 judged, so they are told of the move alone"
            );
            false
        });
        let version = open.then_some(copied.version_uid.as_str());
        negotiate::notices::set_document_moved(&mut resp, version);
    }
    resp
}

/// Whether the caller may read the copy: by their role, by their scopes on its template, and
/// by the verdict of the access evaluator on that document.
///
/// A purpose or a reason they state is for the record they name, whose trail has it: nothing
/// would tell the patient of the other record that it was opened in an emergency.
async fn opens(state: &AppState, copied: &Copied) -> Result<bool, ServiceError> {
    if !reads_records(state) {
        return Ok(false);
    }
    let Some(access) = access_without_reason(state, READS_THE_COPY)? else {
        return Ok(false);
    };
    let covers = |template: Option<&str>| reads_composition(READS_THE_COPY, template);
    let backend = state.backend();
    backend
        .document_opens_to(&access, copied.vo_id, covers)
        .await
}
