// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetype list: `GET /archetypes` pages the ADL 1.4 and ADL 2
//! archetypes, narrowed by a term, a release and whether a template uses
//! them.
//!
//! An archetype id is no patient data, so the narrowing travels in the
//! query string and a narrowed list can be linked.

use axum::extract::Query;
use futures::future::try_join;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::cdr::Cdr;
use crate::cdr::dashboard::Adl;
use crate::http::handlers::templates::DefinitionQuery;
use crate::views::archetypes::{Archetypes, Narrowing};
use crate::views::part::Part;
use crate::views::patients::Window;
use crate::views::templates::{Listing, page};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/archetypes", index);
}

/// `GET /archetypes`: a page of the archetypes the query keeps.
pub async fn index(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Query(query): Query<DefinitionQuery>,
) -> Page {
    let window = Window::new(query.page, query.size);
    let term = query.q.unwrap_or_default().trim().to_owned();
    let narrowing = Narrowing {
        term: (!term.is_empty()).then(|| term.clone()),
        adl: query.adl.as_deref().and_then(Adl::of),
        in_use: query.in_use,
    };
    let read = try_join(
        cdr.archetype_summaries(&credential, Adl::Adl14),
        cdr.archetype_summaries(&credential, Adl::Adl2),
    )
    .await;
    let listing = Part::of("archetype lists", read, |(adl14, adl2)| {
        let (rows, total) = page(narrowing.keep(adl14, adl2), window);
        Listing {
            rows,
            total,
            index: window.index,
            size: window.size,
        }
    });
    let archetypes = Archetypes {
        search: term,
        adl: narrowing.adl,
        in_use: narrowing.in_use,
        listing,
    };
    inertia::render("Archetypes", props! { archetypes => archetypes })
}
