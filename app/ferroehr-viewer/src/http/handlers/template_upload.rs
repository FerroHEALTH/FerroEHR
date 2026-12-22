// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template upload: `GET /templates/upload` draws the form beside the
//! archetypes the CDR stores, and `POST /templates/upload` uploads one
//! operational template and opens its page.

use futures::future::try_join;
use http::StatusCode;
use laravel::http::UploadedFile;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::cdr::Cdr;
use crate::cdr::dashboard::Adl;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/templates/upload", form);
    route.post("/templates/upload", upload);
}

/// A template file as the upload form posts it.
#[laravel::input]
#[validate(anyone)]
pub struct UploadInput {
    /// The ADL release, `1.4` or `2`.
    #[validate(required.message("adl"))]
    adl: String,
    /// The file, an OPT or an ADL 2 operational template.
    #[validate(required.message("template"))]
    template: UploadedFile,
}

impl std::fmt::Debug for UploadInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadInput")
            .field("adl", &self.adl)
            .field("size", &self.template.size())
            .finish_non_exhaustive()
    }
}

/// `GET /templates/upload`: the upload form with the ids of the archetypes
/// the CDR stores, which the preview marks.
pub async fn form(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let read = try_join(
        cdr.archetype_ids(&credential, Adl::Adl14),
        cdr.archetype_ids(&credential, Adl::Adl2),
    )
    .await;
    let held = Part::of("archetype lists", read, |(mut adl14, adl2)| {
        adl14.extend(adl2);
        adl14.sort();
        adl14
    });
    inertia::render("TemplateUpload", props! { held => held })
}

/// `POST /templates/upload`: uploads the template and opens its page.
///
/// # Errors
/// Fails validation with `adl` for a release that is neither `1.4` nor
/// `2`, with `template` when the file cannot be read, the CDR holds its id
/// (`409`) or refuses it (`400`, `422`), and with `cdr` for any other
/// refusal or failure of the CDR.
pub async fn upload(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<UploadInput>,
) -> laravel::Result<Redirect> {
    let Some(adl) = Adl::of(&input.adl) else {
        invalid!(adl => "adl");
    };
    let Ok(content) = input.template.bytes().await else {
        invalid!(template => "unread");
    };
    match cdr.upload_template(&credential, adl, content).await {
        Ok(template_id) => Ok(Redirect::to(format!(
            "/templates/{}",
            openehr_its::rest::client::path_segment(&template_id)
        ))
        .with(NOTICE, "templateUploaded")),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "upload a template", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            match error.refused() {
                Some(StatusCode::CONFLICT) => invalid!(template => "held"),
                Some(StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) => {
                    invalid!(template => "refused")
                }
                _ => invalid!(cdr => failure.to_string()),
            }
        }
    }
}
