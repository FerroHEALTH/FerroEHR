// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A new EHR and an EHR Extract import: each a form page and the post that
//! writes to the CDR under the user's own credential, the import with
//! the viewer's check of it first.
//!
//! A refusal from the CDR comes back to the form as the `cdr` error, whose
//! code is the failure's kind and status (`Failure`'s `Display`), and a
//! subject the CDR already holds as the `subject` error. No subject id,
//! file name or extract content reaches a log line.

use http::StatusCode;
use laravel::http::UploadedFile;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use uuid::Uuid;

use crate::cdr::ehrs::{NewEhr, Subject};
use crate::cdr::import::{Contents, ExtractFormat};
use crate::cdr::{Cdr, CdrError};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::import::Check;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/patients/new", new);
    route.post("/patients/new", create);
    route.get("/patients/import", import_form);
    route.post("/patients/import", import);
    route.get("/patients/import/check", import_form);
    route.post("/patients/import/check", check);
}

/// A new EHR as its form posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct NewEhrInput {
    /// The issuer of the subject id.
    namespace: Option<String>,
    /// The subject id.
    subject: Option<String>,
    /// The EHR id, empty for the CDR to choose one.
    #[validate(uuid.message("ehrId"))]
    ehr_id: Option<Uuid>,
    /// Whether the EHR shows in queries.
    #[serde(default)]
    queryable: bool,
    /// Whether compositions may be committed to it.
    #[serde(default)]
    modifiable: bool,
}

impl std::fmt::Debug for NewEhrInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewEhrInput")
            .field("subject", &self.subject.is_some())
            .field("ehr_id", &self.ehr_id.is_some())
            .field("queryable", &self.queryable)
            .field("modifiable", &self.modifiable)
            .finish_non_exhaustive()
    }
}

/// An EHR Extract file as its form posts it.
#[laravel::input]
#[validate(anyone)]
pub struct ImportInput {
    /// The file, canonical JSON or XML.
    #[validate(required.message("extract"))]
    extract: UploadedFile,
}

impl std::fmt::Debug for ImportInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportInput")
            .field("size", &self.extract.size())
            .finish_non_exhaustive()
    }
}

/// `GET /patients/new`: the new EHR form.
pub async fn new() -> Page {
    inertia::render("Patients/NewEhr", props! {})
}

/// `POST /patients/new`: creates the EHR and opens the new record.
///
/// # Errors
/// Fails validation with `subject` when only one of the namespace and the
/// subject id is given or the CDR already holds the subject or the id, and
/// with `cdr` for any other refusal or failure of the CDR.
pub async fn create(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<NewEhrInput>,
) -> laravel::Result<Redirect> {
    let given = |text: Option<String>| {
        text.map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
    };
    let subject = match (given(input.namespace), given(input.subject)) {
        (Some(namespace), Some(id)) => Some(Subject { namespace, id }),
        (None, None) => None,
        _ => invalid!(subject => "both"),
    };
    let new = NewEhr {
        ehr_id: input.ehr_id,
        subject,
        queryable: input.queryable,
        modifiable: input.modifiable,
    };
    match cdr.create_ehr(&credential, &new).await {
        Ok(ehr_id) => Ok(Redirect::to(format!("/patients/{ehr_id}")).with(NOTICE, "ehrCreated")),
        Err(error) => refused(&error, "create an EHR"),
    }
}

/// `GET /patients/import`: the EHR Extract import form.
pub async fn import_form() -> Page {
    inertia::render("Patients/ImportExtract", props! {})
}

/// `POST /patients/import`: imports the extract and opens the new record.
///
/// # Errors
/// Fails validation with `extract` when the file is neither JSON nor XML or
/// cannot be read, with `subject` when the CDR already holds the EHR or its
/// subject, and with `cdr` for any other refusal or failure of the CDR.
pub async fn import(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<ImportInput>,
) -> laravel::Result<Redirect> {
    let (content, format) = extract_of(input).await?;
    match cdr.import_extract(&credential, content, format).await {
        Ok(made) => {
            let notice = if made.noticed {
                "extractImportedUnchecked"
            } else {
                "extractImported"
            };
            Ok(Redirect::to(format!("/patients/{}", made.ehr_id)).with(NOTICE, notice))
        }
        Err(error) => refused(&error, "import an EHR Extract"),
    }
}

/// `POST /patients/import/check`: what the viewer finds of the extract before
/// its import, drawn on the import page, which keeps the chosen file for the
/// import that follows.
///
/// # Errors
/// Fails validation with `extract` when the file is neither JSON nor XML or
/// cannot be read, and with `cdr` for a refusal or failure of the CDR.
pub async fn check(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<ImportInput>,
) -> laravel::Result<Page> {
    let (content, format) = extract_of(input).await?;
    let check = match Contents::read(&content, format) {
        None => Check::malformed(),
        Some(contents) => match cdr.check_extract(&credential, &contents).await {
            Ok(found) => Check::of(&contents, found),
            Err(error) => return refused(&error, "check an EHR Extract"),
        },
    };
    Ok(inertia::render(
        "Patients/ImportExtract",
        props! { check => check },
    ))
}

/// The content of the posted file and the format it is written in.
///
/// # Errors
/// Fails validation with `extract` when the file cannot be read or is
/// neither JSON nor XML.
async fn extract_of(input: ImportInput) -> laravel::Result<(Vec<u8>, ExtractFormat)> {
    let Ok(content) = input.extract.bytes().await else {
        invalid!(extract => "unread");
    };
    let Some(format) = ExtractFormat::of(&content) else {
        invalid!(extract => "format");
    };
    Ok((content, format))
}

/// The form error for a write the CDR refused: a `409` is a subject or an
/// id it already holds, anything else the failure's code.
fn refused<T>(error: &CdrError, write: &'static str) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    if error.refused() == Some(StatusCode::CONFLICT) {
        invalid!(subject => "held");
    }
    invalid!(cdr => failure.to_string());
}
