// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's export as an EHR Extract, and the move of a record or a party
//! to and from the CDR's archival tier.
//!
//! The export serves the patient's right to a copy and to portability (GDPR
//! Art. 15(3) and Art. 20; EHDS Regulation (EU) 2025/327 Art. 3).
//! Where these actions sit is our own design.

use axum::extract::Path;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::archive::{Move, Moved};
use crate::cdr::{Cdr, Credential, Failure};
use crate::http::middleware::handle_inertia_requests::NOTICE;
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
    route.post("/patients/{ehr_id}/archive", archive);
    route.post("/parties/{uid}/archive", archive_party);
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

/// Which way a record or a party moves, as its confirmation posts it.
#[laravel::input]
#[validate(anyone)]
#[derive(Debug)]
pub struct MoveInput {
    /// Into the archival tier or back.
    #[validate(required.message("way"))]
    way: Move,
}

/// `POST /patients/{ehr_id}/archive`: moves the record to the CDR's archival
/// tier, where reads still serve it and AQL no longer finds it, or back to
/// its primary tier, and goes back to the record.
///
/// # Errors
/// Fails validation with `cdr`, the failure's code, when the CDR refuses or
/// fails the move.
pub async fn archive(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(MoveInput { way }): Valid<MoveInput>,
) -> laravel::Result<Redirect> {
    let notice = match way {
        Move::Archive => "ehrArchived",
        Move::Restore => "ehrRestored",
    };
    let back = format!("/patients/{ehr_id}");
    moved(&cdr, &credential, Moved::Ehr([ehr_id]), way, (back, notice)).await
}

/// `POST /parties/{uid}/archive`: moves the party to the CDR's archival tier
/// or back, and goes back to the party.
///
/// # Errors
/// Fails validation with `cdr`, the failure's code, when the CDR refuses or
/// fails the move.
pub async fn archive_party(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Valid(MoveInput { way }): Valid<MoveInput>,
) -> laravel::Result<Redirect> {
    let notice = match way {
        Move::Archive => "partyArchived",
        Move::Restore => "partyRestored",
    };
    let back = format!("/parties/{uid}");
    moved(&cdr, &credential, Moved::Party([uid]), way, (back, notice)).await
}

/// Moves `what` by `way`, then goes to the page `back` with its notice.
async fn moved(
    cdr: &Cdr,
    credential: &Credential,
    what: Moved,
    way: Move,
    (back, notice): (String, &'static str),
) -> laravel::Result<Redirect> {
    match cdr.move_tier(credential, what, way).await {
        Ok(()) => Ok(Redirect::to(back).with(NOTICE, notice)),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = notice, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    }
}
