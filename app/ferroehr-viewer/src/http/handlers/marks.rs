// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's legal marks and the writes that change them.
//!
//! `GET /patients/{ehr_id}/legal-marks` draws the restriction of processing (GDPR Art. 18), the objection to research
//! processing (GDPR Art. 21(6)), the access delays (EHDS Art. 3(3)) and the
//! retention facts, and the `POST`s below it place a restriction, lift one,
//! record an objection, hold a composition from the person and release one.
//!
//! The paths hold the EHR id alone; a composition a write names travels in
//! the form's body. No note or basis reaches a log line. No openEHR
//! specification governs the page: our own design over FerroEHR's admin
//! extensions.

use axum::extract::Path;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};
use uuid::Uuid;

use crate::cdr::marks::{
    Anchored, Delays, DisposalHolds, Grain, Hold, Object, Objection, Register, Restrict,
    Restrictions, Write,
};
use crate::cdr::{Cdr, CdrError};
use crate::config::Site;
use crate::http::handlers::record::header_beside;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::marks::{Choice, Names, ObjectionView, delays, restrictions, retention};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The most characters a note or a basis holds.
const MOST_CHARACTERS: usize = 500;

/// The grounds a restriction rests on: the four GDPR Art. 18(1) points and a
/// member-state rule, as the CDR's register spells them.
const GROUNDS: [&str; 5] = [
    "gdpr-18-1-a",
    "gdpr-18-1-b",
    "gdpr-18-1-c",
    "gdpr-18-1-d",
    "national",
];

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/{ehr_id}/legal-marks", show);
    route.post("/patients/{ehr_id}/legal-marks/restriction", restrict);
    route.post("/patients/{ehr_id}/legal-marks/restriction/lift", lift);
    route.post("/patients/{ehr_id}/legal-marks/objection", object);
    route.post("/patients/{ehr_id}/legal-marks/hold", hold);
    route.post("/patients/{ehr_id}/legal-marks/release", release);
}

/// `GET /patients/{ehr_id}/legal-marks`: the four marks of the record.
///
/// # Errors
/// Fails with a `404` when the CDR holds no EHR `ehr_id`.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Page> {
    let (head, named, restricted, objection, delayed, anchor, holds) = futures::join!(
        cdr.record_apart(&credential, ehr_id),
        cdr.named_compositions(&credential, ehr_id),
        cdr.legal_register::<Restrictions>(&credential, Register::Restriction, ehr_id),
        cdr.legal_register::<Objection>(&credential, Register::Objection, ehr_id),
        cdr.legal_register::<Delays>(&credential, Register::AccessDelay, ehr_id),
        cdr.legal_register::<Anchored>(&credential, Register::Anchor, ehr_id),
        cdr.legal_register::<DisposalHolds>(&credential, Register::DisposalHolds, ehr_id),
    );
    let record = header_beside(head, restricted.is_ok())?;
    // NOTE: a failed list only leaves each mark's object unnamed and the dialogs without a
    // composition to choose; every register still draws, and the failure is logged.
    let named = match named {
        Ok(named) => named,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "compositions", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            Vec::new()
        }
    };
    let choices: Vec<Choice> = named.iter().map(Choice::from).collect();
    let by_object: Names = named.into_iter().map(|one| (one.vo_id, one)).collect();
    let retained = anchor.and_then(|anchor| holds.map(|holds| retention(anchor, &holds)));
    Ok(inertia::render(
        "Record/LegalMarks",
        props! {
            ehrId => ehr_id,
            record => record,
            restrictions => Part::of("restrictions", restricted, |read| restrictions(read, &by_object)),
            objection => Part::of("objection", objection, ObjectionView::from),
            delays => Part::of("access delays", delayed, |read| delays(read, &by_object)),
            retention => Part::of("retention", retained, std::convert::identity),
            compositions => choices,
            now => jiff::Timestamp::now().to_string(),
        },
    ))
}

/// The answer to a write the CDR took: back to the marks with `notice`.
fn done(ehr_id: Uuid, notice: &'static str) -> Redirect {
    Redirect::to(format!("/patients/{ehr_id}/legal-marks")).with(NOTICE, notice)
}

/// The answer to a write the CDR refused or failed: the form comes back with
/// the failure's code under `cdr`.
fn refused(write: &'static str, error: &CdrError) -> laravel::Result<Redirect> {
    let failure = error.failure();
    tracing::warn!(write, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    invalid!(cdr => failure.to_string());
}

/// `text` trimmed, when it is not empty and at most [`MOST_CHARACTERS`] long.
fn written(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty() && text.chars().count() <= MOST_CHARACTERS)
}

/// A restriction of processing as its dialog posts it.
#[laravel::input]
#[validate(anyone)]
pub struct RestrictInput {
    /// The GDPR Art. 18(1) point or `national`.
    #[validate(required.message("ground"))]
    ground: Option<String>,
    /// The composition it covers, empty for the whole record.
    #[validate(uuid.message("covers"))]
    covers: Option<Uuid>,
    /// The note recorded with it.
    note: Option<String>,
}

impl std::fmt::Debug for RestrictInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestrictInput")
            .field("ground", &self.ground)
            .finish_non_exhaustive()
    }
}

/// `POST /patients/{ehr_id}/legal-marks/restriction`: places a restriction of
/// processing, GDPR Art. 18.
///
/// # Errors
/// Fails validation with `ground` for a ground outside the five, `note` for
/// a note over 500 characters, and `cdr` when the CDR refuses or fails it.
pub async fn restrict(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<RestrictInput>,
) -> laravel::Result<Redirect> {
    let Some(ground) = input
        .ground
        .filter(|ground| GROUNDS.contains(&ground.as_str()))
    else {
        invalid!(ground => "ground");
    };
    let note = match input.note.filter(|note| !note.trim().is_empty()) {
        None => None,
        Some(note) => {
            let Some(note) = written(Some(note)) else {
                invalid!(note => "note");
            };
            Some(note)
        }
    };
    let restrict = Restrict {
        ehr_id,
        vo_id: input.covers,
        ground,
        note,
    };
    match cdr.mark(&credential, Write::Restrict, &restrict).await {
        Ok(()) => Ok(done(ehr_id, "restrictionPlaced")),
        Err(error) => refused("place a restriction", &error),
    }
}

/// The grain of a lift or a release as its button posts it.
#[laravel::input]
#[validate(anyone)]
pub struct GrainInput {
    /// The composition, empty for the whole record.
    #[validate(uuid.message("covers"))]
    covers: Sometimes<Option<Uuid>>,
}

impl std::fmt::Debug for GrainInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrainInput")
            .field(
                "covers",
                &self.covers.present().is_some_and(Option::is_some),
            )
            .finish()
    }
}

/// `POST /patients/{ehr_id}/legal-marks/restriction/lift`: lifts every
/// restriction in force at the grain; the register keeps each request.
///
/// # Errors
/// Fails validation with `covers` for a request that does not say what the
/// lift covers, and with `cdr` when the CDR refuses or fails the lift.
pub async fn lift(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<GrainInput>,
) -> laravel::Result<Redirect> {
    let Sometimes::Present(vo_id) = input.covers else {
        invalid!(covers => "covers");
    };
    let grain = Grain { ehr_id, vo_id };
    match cdr.mark(&credential, Write::Lift, &grain).await {
        Ok(()) => Ok(done(ehr_id, "restrictionLifted")),
        Err(error) => refused("lift a restriction", &error),
    }
}

/// `POST /patients/{ehr_id}/legal-marks/objection`: records the person's
/// objection to research processing, GDPR Art. 21(6).
///
/// # Errors
/// Fails validation with `cdr` when the CDR refuses or fails it.
pub async fn object(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
) -> laravel::Result<Redirect> {
    match cdr
        .mark(
            &credential,
            Write::Object,
            &Object {
                ehr_id,
                objected: true,
            },
        )
        .await
    {
        Ok(()) => Ok(done(ehr_id, "objectionRecorded")),
        Err(error) => refused("record an objection", &error),
    }
}

/// A hold of a composition as its dialog posts it.
#[laravel::input]
#[validate(anyone)]
pub struct HoldInput {
    /// The composition held.
    #[validate(required.message("composition"), uuid.message("composition"))]
    composition: Option<Uuid>,
    /// Why the composition is held, shown in the access-delay register.
    #[validate(required.message("basis"))]
    basis: Option<String>,
    /// The last day of the hold, empty for the CDR's limit.
    until: Option<jiff::civil::Date>,
}

impl std::fmt::Debug for HoldInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HoldInput")
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

/// `POST /patients/{ehr_id}/legal-marks/hold`: holds a composition from the
/// person's own access, EHDS Art. 3(3), until a professional releases it or
/// its last day ends in the site's time zone.
///
/// # Errors
/// Fails validation with `composition` when none is named, `basis` when the
/// basis is empty or longer than 500 characters, and `cdr` when the CDR
/// refuses or fails the hold.
pub async fn hold(
    cdr: Inject<Cdr>,
    site: Inject<Site>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<HoldInput>,
) -> laravel::Result<Redirect> {
    let Some(vo_id) = input.composition else {
        invalid!(composition => "composition");
    };
    let Some(note) = written(input.basis) else {
        invalid!(basis => "basis");
    };
    let until = match input.until {
        None => None,
        Some(day) => {
            let Ok(start) = day.tomorrow().and_then(|next| next.in_tz(&site.time_zone)) else {
                invalid!(until => "until");
            };
            Some(start.timestamp())
        }
    };
    let hold = Hold {
        ehr_id,
        vo_id,
        until,
        note,
    };
    match cdr.mark(&credential, Write::Hold, &hold).await {
        Ok(()) => Ok(done(ehr_id, "compositionHeld")),
        Err(error) => refused("hold a composition", &error),
    }
}

/// `POST /patients/{ehr_id}/legal-marks/release`: releases a held composition
/// to the person.
///
/// # Errors
/// Fails validation with `covers` when no composition is named, and `cdr`
/// when the CDR refuses or fails the release.
pub async fn release(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<GrainInput>,
) -> laravel::Result<Redirect> {
    let Sometimes::Present(Some(vo_id)) = input.covers else {
        invalid!(covers => "covers");
    };
    let grain = Grain {
        ehr_id,
        vo_id: Some(vo_id),
    };
    match cdr.mark(&credential, Write::Release, &grain).await {
        Ok(()) => Ok(done(ehr_id, "compositionReleased")),
        Err(error) => refused("release a composition", &error),
    }
}
