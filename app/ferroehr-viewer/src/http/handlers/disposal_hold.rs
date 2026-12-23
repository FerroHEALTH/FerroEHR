// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's hold from disposal.
//!
//! `POST /patients/{ehr_id}/legal-marks/disposal-hold` places it with its
//! ground and `.../disposal-hold/lift` ends it.
//!
//! The CDR's register takes the retention facts of an EHR whole, so each
//! write reads them first and sends the jurisdiction and the anchor back as
//! they are; the register takes no precondition. No ground reaches a log
//! line. No specification governs the page: our own design.

use axum::extract::Path;
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::marks::{Anchor, Anchored, Anchoring, Holding, Register};
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::marks::{done, refused, written};
use crate::views::user::Signed;

/// The routes of this module, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/patients/{ehr_id}/legal-marks/disposal-hold", place);
    route.post("/patients/{ehr_id}/legal-marks/disposal-hold/lift", lift);
}

/// A hold as its dialog posts it.
#[laravel::input]
#[validate(anyone)]
pub struct PlaceInput {
    /// Why the record is kept past its period.
    #[validate(required.message("ground"))]
    ground: Option<String>,
    /// The jurisdiction, asked for a record that has none recorded.
    jurisdiction: Option<String>,
}

impl std::fmt::Debug for PlaceInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaceInput")
            .field("jurisdiction", &self.jurisdiction)
            .finish_non_exhaustive()
    }
}

/// The retention facts the CDR holds for `ehr_id`.
async fn recorded(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
) -> Result<Option<Anchor>, CdrError> {
    cdr.legal_register::<Anchored>(credential, Register::Anchor, ehr_id)
        .await
        .map(|anchored| anchored.anchor)
}

/// `POST /patients/{ehr_id}/legal-marks/disposal-hold`: keeps the record past
/// its retention period until the hold is lifted.
///
/// # Errors
/// Fails validation with `ground` for a ground that is empty or over 500
/// characters, `jurisdiction` when the record has none and the dialog names
/// none, `held` when a hold is in force already, and `cdr` when the CDR
/// refuses or fails the read or the hold.
pub async fn place(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<PlaceInput>,
) -> laravel::Result<Redirect> {
    const WRITE: &str = "hold a record from disposal";
    let Some(ground) = written(input.ground) else {
        invalid!(ground => "ground");
    };
    let anchor = match recorded(&cdr, &credential, ehr_id).await {
        Ok(anchor) => anchor,
        Err(error) => return refused(WRITE, &error),
    };
    if anchor
        .as_ref()
        .is_some_and(|anchor| anchor.hold_at.is_some())
    {
        invalid!(held => "held");
    }
    let (jurisdiction, anchored_at) = match anchor {
        Some(anchor) => (anchor.jurisdiction, anchor.anchored_at),
        None => match written(input.jurisdiction) {
            Some(jurisdiction) => (jurisdiction, None),
            None => invalid!(jurisdiction => "jurisdiction"),
        },
    };
    let anchoring = Anchoring {
        ehr_id,
        jurisdiction,
        anchored_at,
        hold: Some(Holding {
            hold_at: laravel::now().timestamp(),
            hold_ground: ground,
        }),
    };
    match cdr.anchor(&credential, &anchoring).await {
        Ok(()) => Ok(done(ehr_id, "disposalHeld")),
        Err(error) => refused(WRITE, &error),
    }
}

/// `POST /patients/{ehr_id}/legal-marks/disposal-hold/lift`: ends the hold,
/// so the record's period decides again.
///
/// # Errors
/// Fails validation with `cdr` when the CDR refuses or fails the read or the
/// lift.
pub async fn lift(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Redirect> {
    const WRITE: &str = "lift a hold from disposal";
    let anchor = match recorded(&cdr, &credential, ehr_id).await {
        Ok(Some(anchor)) => anchor,
        // No facts are recorded, so no hold is left to lift.
        Ok(None) => return Ok(done(ehr_id, "disposalReleased")),
        Err(error) => return refused(WRITE, &error),
    };
    let anchoring = Anchoring {
        ehr_id,
        jurisdiction: anchor.jurisdiction,
        anchored_at: anchor.anchored_at,
        hold: None,
    };
    match cdr.anchor(&credential, &anchoring).await {
        Ok(()) => Ok(done(ehr_id, "disposalReleased")),
        Err(error) => refused(WRITE, &error),
    }
}
