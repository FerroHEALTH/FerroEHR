// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetype upload: `GET /archetypes/upload` draws the form beside the
//! archetypes the CDR stores, and `POST /archetypes/upload` uploads one
//! archetype and opens the list.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::Cdr;
use crate::http::handlers::upload::{DefinitionUpload, FORM, LIMIT, held, refused};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/archetypes/upload", form);
    route.post("/archetypes/upload", upload).middleware(FORM);
}

/// `GET /archetypes/upload`: the upload form with the ids of the archetypes
/// the CDR stores, which the preview compares the file's id with.
pub async fn form(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    let held = held(&cdr, &credential).await;
    inertia::render("ArchetypeUpload", props! { held => held, limit => LIMIT })
}

/// `POST /archetypes/upload`: uploads the archetype and opens the list on it.
///
/// # Errors
/// Fails validation as [`DefinitionUpload::read`] and [`refused`] say.
pub async fn upload(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<DefinitionUpload>,
) -> laravel::Result<Redirect> {
    let (adl, content) = input.read().await?;
    match cdr.upload_archetype(&credential, adl, content).await {
        Ok(archetype_id) => Ok(Redirect::to(format!(
            "/archetypes?q={}",
            openehr_its::rest::client::path_segment(&archetype_id)
        ))
        .with(NOTICE, "archetypeUploaded")),
        Err(error) => refused("upload an archetype", &error),
    }
}
