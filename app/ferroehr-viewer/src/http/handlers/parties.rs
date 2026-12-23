// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list: `GET /parties` pages the whole list, `POST /parties`
//! searches and narrows it, and `POST /parties/{uid}/identifier` reveals a
//! person's identifier.
//!
//! A search term travels only in a `POST` body and on to the CDR as a query
//! parameter, and the CDR writes every page, search and reveal to its access
//! log under the user's own credential. No term, name or identifier reaches
//! a log line here.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::parties::{Listed, Narrowing, PartyKind};
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential, Failure};
use crate::http::handlers::patients::PageQuery;
use crate::views::part::Part;
use crate::views::parties::{Listing, Parties, Row};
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
    render(
        &cdr,
        &credential,
        String::new(),
        Narrowing::default(),
        window,
    )
    .await
}

/// `POST /parties`: a page of the parties the term and the filters keep.
pub async fn search(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<SearchInput>,
) -> Page {
    let window = Window::new(input.page, input.size);
    let term = input.q.unwrap_or_default().trim().to_owned();
    let narrowing = Narrowing {
        term: (!term.is_empty()).then(|| term.clone()),
        kind: input.kind.as_deref().and_then(PartyKind::of_class),
    };
    render(&cdr, &credential, term, narrowing, window).await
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

/// A page of the list and its count, with the names of its parties' roles.
async fn listing(
    cdr: &Cdr,
    credential: &Credential,
    narrowing: &Narrowing,
    window: Window,
) -> Result<Listing, CdrError> {
    let offset = u64::from(window.index).saturating_mul(u64::from(window.size));
    let (page, page_parameters) = narrowing.page(offset, window.size);
    let (count, count_parameters) = narrowing.count();
    let (set, total) = futures::future::try_join(
        cdr.query(credential, Scope::Population, &page, &page_parameters),
        cdr.count(credential, Scope::Population, &count, &count_parameters),
    )
    .await?;
    let parties = Listed::of(&set)?;
    let ids: Vec<&str> = parties.iter().map(|party| party.uid.as_str()).collect();
    let (names, apart) = futures::join!(
        cdr.role_names(credential, &parties),
        cdr.count_apart(credential, &ids),
    );
    let (apart, uncounted) = match apart {
        Ok(apart) => (Some(apart), None),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "relationship counts", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            (None, Some(failure))
        }
    };
    let (names, roles) = match names {
        Ok(names) => (names, None),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "role names", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            (BTreeMap::new(), Some(failure))
        }
    };
    Ok(Listing {
        rows: parties
            .into_iter()
            .map(|party| Row::of(party, &names, apart.as_ref()))
            .collect(),
        total,
        index: window.index,
        size: window.size,
        roles,
        relationships: uncounted,
    })
}

/// The page of `narrowing` in `window`.
async fn render(
    cdr: &Cdr,
    credential: &Credential,
    term: String,
    narrowing: Narrowing,
    window: Window,
) -> Page {
    let read = listing(cdr, credential, &narrowing, window).await;
    let parties = Parties {
        search: term,
        kind: narrowing.kind,
        listing: Part::of("parties", read, |listing| listing),
    };
    inertia::render("Parties", props! { parties => parties })
}
