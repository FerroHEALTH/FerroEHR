// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's export as an EHR Extract.
//!
//! The export serves the patient's right to a copy and to portability (GDPR
//! Art. 15(3) and Art. 20; EHDS Regulation (EU) 2025/327 Art. 3).
//! Where it sits is our own design.

use axum::extract::Path;
use laravel::prelude::*;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::{Cdr, Failure};
use crate::views::user::Signed;

/// The EHR Extract of one record, or how its read failed.
#[derive(Serialize)]
pub struct Extract {
    /// The extract's JSON text, when it read.
    text: Option<String>,
    /// How the read failed, when it did.
    failure: Option<Failure>,
}

impl std::fmt::Debug for Extract {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Extract")
            .field("read", &self.text.is_some())
            .field("failure", &self.failure)
            .finish()
    }
}

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/extract", extract);
}

/// `GET /patients/{ehr_id}/extract`: the record as one EHR Extract, which
/// the page saves as a file.
pub async fn extract(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> Json<Extract> {
    Json(match cdr.export_ehr(&credential, ehr_id).await {
        Ok(text) => Extract {
            text: Some(text),
            failure: None,
        },
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "EHR extract", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            Extract {
                text: None,
                failure: Some(failure),
            }
        }
    })
}
