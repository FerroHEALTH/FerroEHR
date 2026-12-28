// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list: `GET /parties` pages the whole list, `POST /parties`
//! searches and narrows it, and `POST /parties/{uid}/identifier` reveals a
//! person's identifier.
//!
//! A search term travels only in a `POST` body, here and on to the CDR, and the CDR writes every page, search and reveal to its access
//! log under the user's own credential. No term, name or identifier reaches
//! a log line here.

use std::collections::BTreeSet;

use axum::Json;
use axum::extract::{Path, Query};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::parties::{Listed, Narrowing, PartyKind, object_id, parts};
use crate::cdr::party::parties;
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential, Failure};
use crate::http::handlers::patients::PageQuery;
use crate::views::part::Part;
use crate::views::party_list::{Listing, Parties, Row, beside};
use crate::views::patients::Window;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/parties", index);
    route.post("/parties", search);
    route.post("/parties/{uid}/identifier", reveal);
}

/// A search or a narrowing of the list.
#[laravel::input]
#[validate(anyone)]
pub struct SearchInput {
    /// A part of a name, or a whole identifier.
    q: Option<String>,
    /// The zero-based page.
    page: Option<u32>,
    /// The page size.
    size: Option<u16>,
    /// One kind, by its RM class.
    kind: Option<String>,
}

impl std::fmt::Debug for SearchInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchInput")
            .field("q", &self.q.is_some())
            .field("page", &self.page)
            .field("size", &self.size)
            .field("kind", &self.kind)
            .finish()
    }
}

/// A revealed identifier, or how its read failed.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revealed {
    /// The whole identifier, when the person holds one.
    identifier: Option<String>,
    /// How the read failed, when it did.
    failure: Option<Failure>,
}

/// `GET /parties`: a page of the whole list.
pub async fn index(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Query(query): Query<PageQuery>,
) -> Page {
    let window = Window::new(query.page, query.size);
    render(&cdr, &credential, String::new(), None, window).await
}

/// `POST /parties`: a page of the parties the term and the filters keep.
pub async fn search(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<SearchInput>,
) -> Page {
    let window = Window::new(input.page, input.size);
    let term = input.q.unwrap_or_default().trim().to_owned();
    let kind = input.kind.as_deref().and_then(PartyKind::of_class);
    render(&cdr, &credential, term, kind, window).await
}

/// `POST /parties/{uid}/identifier`: the whole identifier of one person,
/// read from the person's latest version, which the CDR logs.
pub async fn reveal(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
) -> Json<Revealed> {
    Json(
        match cdr
            .party(&credential, PartyKind::Person, uid)
            .await
            .and_then(|party| Listed::of_party(&party))
        {
            Ok(person) => Revealed {
                identifier: person.identifier.map(|identifier| identifier.id),
                failure: None,
            },
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "party identifier", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                Revealed {
                    identifier: None,
                    failure: Some(failure),
                }
            }
        },
    )
}

/// The page of the parties of `kind` that `term` finds, in `window`.
async fn render(
    cdr: &Cdr,
    credential: &Credential,
    term: String,
    kind: Option<PartyKind>,
    window: Window,
) -> Page {
    let narrowing = Narrowing {
        term: (!term.is_empty()).then(|| term.clone()),
        kind,
    };
    let read = listed(cdr, credential, &narrowing, window).await;
    let page = Parties {
        search: term,
        kind,
        listing: Part::of("parties", read, std::convert::identity),
    };
    inertia::render("Parties", props! { parties => page })
}

/// The page `window` of the parties `narrowing` keeps, with the roles and
/// the performers they name.
async fn listed(
    cdr: &Cdr,
    credential: &Credential,
    narrowing: &Narrowing,
    window: Window,
) -> Result<Listing, CdrError> {
    let offset = u64::from(window.index) * u64::from(window.size);
    let (page, parameters) = narrowing.page(offset, window.size);
    let (count, _) = narrowing.count();
    let (set, total) = tokio::try_join!(
        cdr.query(credential, Scope::Population, &page, &parameters),
        cdr.count(credential, Scope::Population, &count, &parameters),
    )?;
    let page = parties(&set)?;
    let named: BTreeSet<String> = page.iter().flat_map(beside).collect();
    let ids: Vec<&str> = page
        .iter()
        .filter_map(|party| Some(object_id(parts(party).uid?.value())))
        .collect();
    let (read, apart) = futures::join!(
        cdr.parties_of(credential, &named),
        cdr.count_apart(credential, &ids),
    );
    let read = read?;
    Ok(Listing {
        rows: page
            .iter()
            .map(|party| Row::of(party, &read))
            .collect::<Result<_, _>>()?,
        total,
        index: window.index,
        size: window.size,
        apart: Part::of("relationship counts", apart, std::convert::identity),
    })
}
