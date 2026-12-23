// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template upload: `GET /templates/upload` draws the form beside the
//! archetypes the CDR stores, and `POST /templates/upload` uploads one
//! operational template and opens its page.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::Cdr;
use crate::http::handlers::upload::{DefinitionUpload, FORM, LIMIT, held, refused};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/templates/upload", form);
    route.post("/templates/upload", upload).middleware(FORM);
}

/// `GET /templates/upload`: the upload form with the ids of the archetypes
/// the CDR stores, which the preview marks.
pub async fn form(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let held = held(&cdr, &credential).await;
    inertia::render("TemplateUpload", props! { held => held, limit => LIMIT })
}

/// `POST /templates/upload`: uploads the template and opens its page.
///
/// # Errors
/// Fails validation as [`DefinitionUpload::read`] and [`refused`] say.
pub async fn upload(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<DefinitionUpload>,
) -> laravel::Result<Redirect> {
    let (adl, content) = input.read().await?;
    match cdr.upload_template(&credential, adl, content).await {
        Ok(template_id) => Ok(Redirect::to(format!(
            "/templates/{}",
            openehr_its::rest::client::path_segment(&template_id)
        ))
        .with(NOTICE, "templateUploaded")),
        Err(error) => refused("upload a template", &error),
    }
}
