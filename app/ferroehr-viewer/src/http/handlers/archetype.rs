// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An archetype's page and its file: `GET /archetypes/{archetype_id}` draws
//! its definition, the templates that use it and its description, and
//! `…/download` serves its ADL source.
//!
//! An archetype id is no patient data, so it travels in the path.

use axum::extract::Path;
use futures::StreamExt as _;
use futures::future::try_join;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::archetypes::Summary;
use crate::cdr::dashboard::Adl;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::template::{file, unread};
use crate::http::handlers::templates::AT_ONCE;
use crate::views::archetype::{ArchetypePage, Definition, Header, User};
use crate::views::archetypes::Row;
use crate::views::part::Part;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/archetypes/{archetype_id}", show);
    route.get("/archetypes/{archetype_id}/download", download);
}

/// The archetype `archetype_id` among both lists of the CDR, with its
/// release: `Ok(None)` when neither holds it.
async fn held(
    cdr: &Cdr,
    credential: &Credential,
    archetype_id: &str,
) -> Result<Option<(Adl, Summary)>, CdrError> {
    let (adl14, adl2) = try_join(
        cdr.archetype_summaries(credential, Adl::Adl14),
        cdr.archetype_summaries(credential, Adl::Adl2),
    )
    .await?;
    Ok(adl14
        .into_iter()
        .map(|summary| (Adl::Adl14, summary))
        .chain(adl2.into_iter().map(|summary| (Adl::Adl2, summary)))
        .find(|(_, summary)| summary.archetype_id == archetype_id))
}

/// The templates `ids` with the compositions that use each.
async fn users(cdr: &Cdr, credential: &Credential, ids: Vec<String>) -> Vec<User> {
    futures::stream::iter(ids)
        .map(async |id| {
            let compositions = cdr.template_uses(credential, &id).await;
            if let Err(error) = &compositions {
                let failure = error.failure();
                tracing::warn!(read = "template uses", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            }
            User {
                id,
                // NOTE: a count the CDR does not answer is drawn as unknown, so a refusal never reads as zero.
                compositions: compositions.ok(),
            }
        })
        .buffered(AT_ONCE)
        .collect()
        .await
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
    let (adl, summary) = match held(&cdr, &credential, &archetype_id).await {
        Ok(Some(found)) => found,
        Ok(None) => laravel::abort!(404),
        Err(error) => {
            return Ok(render(ArchetypePage {
                id: archetype_id,
                header: Part::of("archetype lists", Err(error), |header: Header| header),
                definition: None,
            }));
        }
    };
    let (templates, source) = futures::future::join(
        users(&cdr, &credential, summary.templates.clone()),
        cdr.archetype_source(&credential, adl, &archetype_id),
    )
    .await;
    let definition = match source {
        Ok(text) => read(text, adl).await,
        Err(error) => Err(error),
    };
    Ok(render(ArchetypePage {
        id: archetype_id,
        header: Part::Read {
            value: Header {
                archetype: Row::of(adl, summary),
                templates,
            },
        },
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
        Ok(Some((adl, _))) => adl,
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
