// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The SMART EHR launch of an app from a patient's record.
//!
//! SMART App Launch 2.2.0, Launch App: EHR Launch: the viewer registers the
//! record's context at FerroSMART and sends the browser to the app's launch
//! URL.
//! Where in the record the launch sits is our own design.

use axum::extract::Path;
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::Cdr;
use crate::launch::{Context, LaunchError, Launcher};
use crate::views::user::Signed;

/// The launch a record's menu posts.
#[laravel::input]
#[validate(anyone)]
pub struct LaunchInput {
    /// The app's client id at FerroSMART.
    #[validate(required.message("app"))]
    app: String,
}

impl std::fmt::Debug for LaunchInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchInput")
            .field("app", &self.app)
            .finish()
    }
}

/// The launcher the viewer runs with, `None` when `[launch]` lists no app.
#[derive(Debug, Clone)]
pub struct Launch(pub Option<Launcher>);

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/patients/{ehr_id}/launch", launch);
}

/// `POST /patients/{ehr_id}/launch`: launches the app the post names in
/// the record's context and answers the browser with the app's launch URL,
/// an Inertia external visit (`409` with `X-Inertia-Location`).
///
/// # Errors
/// Answers `404` when the viewer launches no app, fails validation with
/// `cdr` when the EHR's status does not read, and with `launch` when
/// FerroSMART does not register the launch: `unknown` for an app the viewer
/// does not offer, `refused:<status>` for its refusal, `unreachable`
/// otherwise.
pub async fn launch(
    cdr: Inject<Cdr>,
    launch: Inject<Launch>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(input): Valid<LaunchInput>,
) -> laravel::Result<laravel::inertia::HttpResponse> {
    let Some(launcher) = &launch.0 else {
        laravel::abort!(404);
    };
    let subject = match cdr.subject(&credential, ehr_id).await {
        Ok(subject) => subject,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "subject", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    };
    let ehr = ehr_id.to_string();
    let context = Context {
        ehr_id: &ehr,
        subject: subject
            .as_ref()
            .map(|subject| (subject.id.as_str(), subject.namespace.as_str())),
    };
    match launcher.launch(&input.app, context).await {
        Ok(url) => laravel::inertia::location(url.as_str()),
        Err(error) => {
            tracing::warn!(error = %error, "a SMART launch was not registered");
            let code = match error {
                LaunchError::UnknownApp => String::from("unknown"),
                LaunchError::Refused { status, .. } => format!("refused:{}", status.as_u16()),
                LaunchError::Assertion(_)
                | LaunchError::Unreachable(_)
                | LaunchError::Answer(_)
                | LaunchError::NoEndpoint => String::from("unreachable"),
            };
            invalid!(launch => code);
        }
    }
}
