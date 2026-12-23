// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The template list: `GET /templates` pages the ADL 1.4 and ADL 2
//! templates, narrowed by a term, a release and whether a composition uses
//! them.
//!
//! A template id is no patient data, so the narrowing travels in the query
//! string and a narrowed list can be linked.

use std::collections::BTreeSet;

use axum::extract::Query;
use futures::StreamExt as _;
use futures::future::try_join3;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Deserialize;

use crate::cdr::dashboard::TemplateKind;
use crate::cdr::{Cdr, CdrError, Credential};
use crate::views::part::Part;
use crate::views::patients::Window;
use crate::views::templates::{Adl, Held, Listing, Narrowing, Row, Templates, page};
use crate::views::user::Signed;

/// The templates of a page whose counts are read at once.
const AT_ONCE: usize = 8;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/templates", index);
}

/// The list a `GET` asks for.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct TemplateQuery {
    /// A part of the id or the concept.
    pub q: Option<String>,
    /// One ADL release, `1.4` or `2`.
    pub adl: Option<String>,
    /// Only the templates in use, or only those not in use.
    pub in_use: Option<bool>,
    /// The zero-based page.
    pub page: Option<u32>,
    /// The page size.
    pub size: Option<u16>,
}

/// The archetypes and compositions of one template, each `None` when the
/// CDR did not answer.
pub(crate) async fn counted(cdr: &Cdr, credential: &Credential, template: Held) -> Row {
    let kind = match template.adl {
        Adl::Adl14 => TemplateKind::Adl14,
        Adl::Adl2 => TemplateKind::Adl2,
    };
    let (archetypes, compositions) = futures::future::join(
        cdr.template_archetypes(credential, kind, &template.id),
        cdr.template_uses(credential, &template.id),
    )
    .await;
    for failure in [archetypes.as_ref().err(), compositions.as_ref().err()]
        .into_iter()
        .flatten()
        .map(CdrError::failure)
    {
        tracing::warn!(read = "template counts", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
    }
    Row {
        id: template.id,
        concept: template.concept,
        adl: template.adl,
        // NOTE: a count the CDR does not answer is drawn as unknown, so a refusal never reads as zero.
        archetypes: archetypes.ok(),
        compositions: compositions.ok(),
        uploaded: template.uploaded,
    }
}

/// The page of the list `narrowing` keeps in `window`.
async fn listing(
    cdr: &Cdr,
    credential: &Credential,
    narrowing: &Narrowing,
    window: Window,
) -> Result<Listing<Row>, CdrError> {
    let (adl14, adl2, in_use) = try_join3(
        cdr.templates(credential, TemplateKind::Adl14),
        cdr.templates(credential, TemplateKind::Adl2),
        async {
            if narrowing.in_use.is_some() {
                cdr.templates_in_use(credential).await
            } else {
                Ok(BTreeSet::new())
            }
        },
    )
    .await?;
    let kept = narrowing.keep(Held::of(adl14, adl2), &in_use);
    let (shown, total) = page(kept, window);
    let rows = futures::stream::iter(shown)
        .map(|template| counted(cdr, credential, template))
        .buffered(AT_ONCE)
        .collect()
        .await;
    Ok(Listing {
        rows,
        total,
        index: window.index,
        size: window.size,
    })
}

/// `GET /templates`: a page of the templates the query keeps.
pub async fn index(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Query(query): Query<TemplateQuery>,
) -> Page {
    let window = Window::new(query.page, query.size);
    let term = query.q.unwrap_or_default().trim().to_owned();
    let narrowing = Narrowing {
        term: (!term.is_empty()).then(|| term.clone()),
        adl: query.adl.as_deref().and_then(Adl::of),
        in_use: query.in_use,
    };
    let read = listing(&cdr, &credential, &narrowing, window).await;
    let templates = Templates {
        search: term,
        adl: narrowing.adl,
        in_use: narrowing.in_use,
        listing: Part::of("templates", read, |listing| listing),
    };
    inertia::render("Templates", props! { templates => templates })
}
