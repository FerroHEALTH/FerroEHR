// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An archetype's page and its file: `GET /archetypes/{archetype_id}` draws
//! its definition and its description, and `…/download` serves its ADL source.
//!
//! An archetype id is no patient data, so it travels in the path.

use axum::extract::Path;
use futures::future::try_join;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::dashboard::Adl;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::template::{file, unread};
use crate::views::archetype::{ArchetypePage, Definition};
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/archetypes/{archetype_id}", show);
    route.get("/archetypes/{archetype_id}/download", download);
}

/// The release of the archetype `archetype_id`, by the list of the CDR that
/// holds it: `Ok(None)` when neither does.
async fn held(
    cdr: &Cdr,
    credential: &Credential,
    archetype_id: &str,
) -> Result<Option<Adl>, CdrError> {
    let (adl14, adl2) = try_join(
        cdr.archetype_ids(credential, Adl::Adl14),
        cdr.archetype_ids(credential, Adl::Adl2),
    )
    .await?;
    let holds = |ids: &[String]| ids.iter().any(|id| id == archetype_id);
    Ok(if holds(&adl14) {
        Some(Adl::Adl14)
    } else {
        holds(&adl2).then_some(Adl::Adl2)
    })
}

/// The stack an ADL source is read on. The reader recurses with the nesting
/// of the source, past the 2 MiB of a worker of the runtime. The reservation
/// is virtual: pages are committed only as the stack grows.
const READER_STACK_BYTES: usize = 256 * 1024 * 1024;

/// Reads the ADL source `text` of `adl` on a thread with
/// [`READER_STACK_BYTES`] of stack.
///
/// # Errors
/// Returns [`CdrError::Shape`] for a text that does not read as an
/// archetype, or when its thread ends without an answer.
async fn read(text: String, adl: Adl) -> Result<Definition, CdrError> {
    let (answer, answered) = futures::channel::oneshot::channel();
    std::thread::Builder::new()
        .name(String::from("adl-reader"))
        .stack_size(READER_STACK_BYTES)
        .spawn(move || {
            // The receiver is gone only when the request was cancelled.
            drop(answer.send(Definition::of(&text, adl)));
        })
        .map_err(|error| {
            tracing::error!(%error, "the ADL reader thread did not start");
            CdrError::Shape
        })?;
    answered.await.ok().flatten().ok_or(CdrError::Shape)
}

/// `GET /archetypes/{archetype_id}`: the archetype's page.
///
/// # Errors
/// Fails with a `404` when the CDR stores no such archetype.
pub async fn show(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(archetype_id): Path<String>,
) -> laravel::Result<Page> {
    let adl = match held(&cdr, &credential, &archetype_id).await {
        Ok(Some(found)) => found,
        Ok(None) => laravel::abort!(404),
        Err(error) => {
            return Ok(render(ArchetypePage {
                id: archetype_id,
                adl: Part::of("archetype lists", Err(error), |adl: Adl| adl),
                definition: None,
            }));
        }
    };
    let definition = match cdr.archetype_source(&credential, adl, &archetype_id).await {
        Ok(text) => read(text, adl).await,
        Err(error) => Err(error),
    };
    Ok(render(ArchetypePage {
        id: archetype_id,
        adl: Part::Read { value: adl },
        definition: Some(Part::of("archetype source", definition, |read| read)),
    }))
}

/// The rendered archetype page.
fn render(archetype: ArchetypePage) -> Page {
    inertia::render("Archetype", props! { archetype => archetype })
}

/// `GET /archetypes/{archetype_id}/download`: the ADL source as a file,
/// `.adl` for ADL 1.4 and `.adls` for ADL 2.
///
/// # Errors
/// Fails with a `404` when the CDR stores no such archetype, and a `502`
/// when it does not answer its source.
pub async fn download(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(archetype_id): Path<String>,
) -> laravel::Result<Response> {
    let adl = match held(&cdr, &credential, &archetype_id).await {
        Ok(Some(adl)) => adl,
        Ok(None) => laravel::abort!(404),
        Err(error) => return unread("archetype lists", &error),
    };
    let ending = match adl {
        Adl::Adl14 => "adl",
        Adl::Adl2 => "adls",
    };
    match cdr.archetype_source(&credential, adl, &archetype_id).await {
        Ok(text) => Ok(file(
            &archetype_id,
            ending,
            "text/plain; charset=utf-8",
            text,
        )),
        Err(error) => unread("archetype source", &error),
    }
}
