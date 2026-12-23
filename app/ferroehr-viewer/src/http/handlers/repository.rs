// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator's actions on the repository and on a person's binding key.
//!
//! `POST /server/repository/dump` and `POST /server/repository/load` answer
//! one JSON object a line while the CDR works, each a [`Step`] the page draws
//! in place, and `POST /parties/{uid}/binding-key` goes back to the person. The CDR's
//! admin role decides each. Where they sit is our own design.

use axum::extract::Path;
use ferrohealth_secret::secret::Secret;
use futures::StreamExt as _;
use laravel::http::Streamed;
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::repository::{Compression, Dump, Format, NDJSON, Step, Transfer, Work};
use crate::cdr::{Cdr, CdrError};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::user::Signed;

/// The routes of this module's actions, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/server/repository/dump", dump);
    route.post("/server/repository/load", load);
    route.post("/parties/{uid}/binding-key", rekey);
}

/// The answer to the browser: one line for each step of `begun`, or the one
/// line of work the CDR did not begin. A browser that leaves ends the answer,
/// and the CDR goes on.
fn steps(what: &'static str, begun: Result<Work, CdrError>) -> Streamed {
    let (refused, work) = match begun {
        Ok(work) => (None, Some(work)),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = what, kind = ?failure.kind, status = ?failure.status, "the CDR did not begin the work");
            (Some(Step::Failed { failure }), None)
        }
    };
    let working = futures::stream::unfold(work, |work: Option<Work>| async move {
        let mut work = work?;
        let step = work.next().await?;
        Some((step, Some(work)))
    });
    let lines = futures::stream::iter(refused)
        .chain(working)
        .map(|step| format!("{}\n", serde_json::json!(step)));
    Streamed::new(lines).content_type(NDJSON)
}

/// A dump as the dialog posts it.
#[laravel::input]
#[validate(anyone)]
#[derive(Debug)]
pub struct DumpInput {
    /// The archive's location on the CDR's file system.
    #[validate(required.message("location"))]
    location: String,
    /// How the content is written.
    #[validate(required.message("format"))]
    format: Format,
    /// The container, or empty for loose files.
    compression: Option<Compression>,
}

/// `POST /server/repository/dump`: writes every EHR to an archive.
pub async fn dump(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<DumpInput>,
) -> Streamed {
    let dump = Transfer::Dump(Dump {
        location: input.location,
        format: input.format,
        compression: input.compression,
    });
    steps("dump", cdr.transfer(&credential, &dump).await)
}

/// A load as the dialog posts it.
#[laravel::input]
#[validate(anyone)]
#[derive(Debug)]
pub struct LoadInput {
    /// The archive's location on the CDR's file system.
    #[validate(required.message("location"))]
    location: String,
}

/// `POST /server/repository/load`: reads an archive into the repository.
pub async fn load(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<LoadInput>,
) -> Streamed {
    let load = Transfer::Load {
        location: input.location,
    };
    steps("load", cdr.transfer(&credential, &load).await)
}

/// A new binding key as the dialog posts it; no `Debug` shows the key.
#[laravel::input]
#[validate(anyone)]
pub struct RekeyInput {
    /// The issuer, as the CDR's configuration names it.
    #[validate(required.message("issuer"))]
    issuer: String,
    /// The person's id at that issuer.
    #[validate(required.message("key"))]
    key: String,
}

impl std::fmt::Debug for RekeyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RekeyInput")
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

/// `POST /parties/{uid}/binding-key`: gives a person another binding key and
/// goes back to the person.
///
/// # Errors
/// Fails validation with `cdr`, the failure's code, when the CDR refuses or
/// fails the change.
pub async fn rekey(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Valid(RekeyInput { issuer, key }): Valid<RekeyInput>,
) -> laravel::Result<Redirect> {
    match cdr
        .rekey(&credential, uid, &issuer, &Secret::new(key))
        .await
    {
        Ok(()) => Ok(Redirect::to(format!("/parties/{uid}")).with(NOTICE, "bindingKeyChanged")),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "binding key", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    }
}
