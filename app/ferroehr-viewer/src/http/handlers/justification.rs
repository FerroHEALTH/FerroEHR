// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A reason to open one record outside the user's care relationships:
//! `POST /patients/{ehr_id}/justification` keeps it for that record for
//! [`LIFETIME`], and `DELETE` ends it.
//!
//! It is kept in the server-side session record (`ferrohealth-session`),
//! never in a cookie or the page. The CDR alone decides whether it admits
//! the access and whether that is an emergency, and writes it to the access
//! log the person reads. No specification governs the viewer: our own
//! design; the reason in an emergency is EHDS Art. 11(5).

use std::time::Duration;

use axum::extract::Path;
use ferrohealth_secret::secret::Secret;
use ferrohealth_session::justification::Justified;
use ferrohealth_session::sessions::Sessions;
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::Cdr;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::user::Signed;

/// How long a stated reason holds.
pub const LIFETIME: Duration = Duration::from_mins(15);

/// The longest reason the CDR takes, in characters.
const MOST_CHARACTERS: usize = 1000;

/// The routes of this module, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/patients/{ehr_id}/justification", state);
    route.delete("/patients/{ehr_id}/justification", end);
}

/// The purpose and the reason, as the page of a refused record posts them.
#[laravel::input]
#[validate(anyone)]
pub struct Reason {
    /// The purpose of use, a code the CDR accepts.
    #[validate(required.message("purpose"))]
    purpose: String,
    /// Why the user opens the record, in their own words.
    #[validate(required.message("reason"))]
    reason: String,
}

impl std::fmt::Debug for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The reason may hold health data.
        f.debug_struct("Reason")
            .field("purpose", &self.purpose)
            .finish_non_exhaustive()
    }
}

/// Whether the CDR takes `reason`: 1 to 1000 characters and no control
/// character.
fn takes(reason: &str) -> bool {
    !reason.is_empty()
        && reason.chars().count() <= MOST_CHARACTERS
        && !reason.chars().any(char::is_control)
}

/// `POST /patients/{ehr_id}/justification`: keeps the reason for the record
/// and goes back to the page, which asks the CDR again.
///
/// # Errors
/// Fails validation with `reason` for one the CDR would not take, `purpose`
/// for a code it does not accept and `cdr`, the failure's code, when it
/// cannot say; and with a `500` when the session store cannot keep it.
pub async fn state(
    cdr: Inject<Cdr>,
    sessions: Inject<Sessions>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    request: Request,
) -> laravel::Result<Redirect> {
    let headers = request.headers().clone();
    let input: Reason = request.validate().await?;
    let reason = input.reason.trim();
    if !takes(reason) {
        invalid!(reason => "reason");
    }
    match cdr.offered(&credential).await {
        Ok(Some(offered)) if offered.takes_a_reason() && offered.accepts(&input.purpose) => {}
        Ok(_) => invalid!(purpose => "purpose"),
        Err(error) => invalid!(cdr => error.failure().to_string()),
    }
    let kept = sessions
        .justify(
            &headers,
            &ehr_id.to_string(),
            &input.purpose,
            Secret::new(reason),
            LIFETIME,
        )
        .map_err(|error| {
            tracing::error!(error = %error, "a justification could not be kept");
            laravel::abort(500)
        })?;
    match kept {
        Justified::Kept(_) => Ok(Redirect::back().status(303)),
        _ => laravel::abort!(401),
    }
}

/// `DELETE /patients/{ehr_id}/justification`: ends the reason and leaves the
/// record.
///
/// # Errors
/// Fails with a `500` when the session store cannot be written.
pub async fn end(
    sessions: Inject<Sessions>,
    Path(ehr_id): Path<Uuid>,
    request: Request,
) -> laravel::Result<Redirect> {
    sessions
        .end_justification(request.headers(), &ehr_id.to_string())
        .map_err(|error| {
            tracing::error!(error = %error, "a justification could not be ended");
            laravel::abort(500)
        })?;
    Ok(Redirect::to("/patients")
        .status(303)
        .with(NOTICE, "justificationEnded"))
}

#[cfg(test)]
mod tests {
    use super::takes;

    #[test]
    fn a_reason_is_one_to_a_thousand_characters_with_no_control() {
        assert!(takes("Überwiesen von der Notaufnahme"));
        assert!(takes(&"é".repeat(1000)));
        assert!(!takes(""));
        assert!(!takes(&"é".repeat(1001)));
        assert!(!takes("line\nbreak"));
    }
}
