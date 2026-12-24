// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's export as an EHR Extract and its return from the CDR's archival
//! tier, and the move of a party to and from it.
//!
//! The export serves the patient's right to a copy and to portability (GDPR
//! Art. 15(3) and Art. 20; EHDS Regulation (EU) 2025/327 Art. 3).
//! Where these actions sit is our own design.

use axum::extract::Path;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::archive::{Move, TierMove, may_archive};
use crate::cdr::parties::class_of;
use crate::cdr::{Cdr, CdrError, Credential, Failure};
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
    route.post("/patients/{ehr_id}/restore", restore);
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

/// Which way a party moves, as its confirmation posts it.
#[laravel::input]
#[validate(anyone)]
#[derive(Debug)]
pub struct MoveInput {
    /// Into the archival tier or back.
    #[validate(required.message("way"))]
    way: Move,
}

/// `POST /patients/{ehr_id}/restore`: brings the record back from the CDR's
/// archival tier, so AQL finds it again, and goes back to the record.
///
/// # Errors
/// Fails validation with `cdr`, the failure's code, when the CDR refuses or
/// fails the move.
pub async fn restore(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Redirect> {
    let back = format!("/patients/{ehr_id}");
    let step = TierMove::RestoreEhr(ehr_id);
    moved(&cdr, &credential, step, (back, "ehrRestored")).await
}

/// `POST /parties/{uid}/archive`: moves the party to the CDR's archival tier
/// or back, and goes back to the party.
///
/// # Errors
/// Answers `404` for the archive of a party the CDR does not hold or whose
/// class [`may_archive`] refuses. Fails validation with `cdr`, the failure's
/// code, when the CDR refuses or fails the read or the move.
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
    if way == Move::Archive {
        match cdr.party_of_any_kind(&credential, uid).await {
            Ok(Some(party)) if may_archive(class_of(&party)) => {}
            Ok(_) => laravel::abort!(404),
            Err(error) => return refused(notice, &error),
        }
    }
    let back = format!("/parties/{uid}");
    moved(&cdr, &credential, TierMove::Party(uid, way), (back, notice)).await
}

/// Makes `step`, then goes to the page `back` with its notice.
async fn moved(
    cdr: &Cdr,
    credential: &Credential,
    step: TierMove,
    (back, notice): (String, &'static str),
) -> laravel::Result<Redirect> {
    match cdr.move_tier(credential, step).await {
        Ok(()) => Ok(Redirect::to(back).with(NOTICE, notice)),
        Err(error) => refused(notice, &error),
    }
}

/// Fails validation with `cdr`, the code of `error`, which kept `notice` from
/// being true.
fn refused(notice: &'static str, error: &CdrError) -> laravel::Result<Redirect> {
    let failure = error.failure();
    tracing::warn!(write = notice, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    invalid!(cdr => failure.to_string());
}
