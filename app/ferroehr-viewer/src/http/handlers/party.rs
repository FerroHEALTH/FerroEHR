// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party's page: `GET /parties/{uid}` shows its details and versions and
//! `GET /parties/{uid}/relationships` a page of its relationships.
//!
//! A relationship can name a patient, whom the CDR then logs, so the page
//! opens on the details and reads a relationship only on the tab that shows
//! it (Regulation (EU) 2016/679 Art. 5(1)(c), data minimisation).
//!
//! The path holds the party's versioned-object id, an id the CDR mints. The
//! CDR writes every read to its access log under the user's own credential.

use std::collections::BTreeSet;

use axum::extract::{Path, Query};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use openehr_rm::v1_2::demographic::party::Party;
use uuid::Uuid;

use crate::cdr::parties::{id_text, object_id, parts};
use crate::cdr::{Cdr, CdrError, Credential, Failure, FailureKind};
use crate::http::handlers::patients::PageQuery;
use crate::views::composition::revisions;
use crate::views::part::Part;
use crate::views::party::{
    Details, Header, PartyPage, RelationshipList, Slots, Tab, ends, held, own, relationships,
    targets,
};
use crate::views::patients::Window;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/parties/{uid}", show);
    route.get("/parties/{uid}/relationships", related);
}

/// `GET /parties/{uid}/relationships`: the party and a page of its
/// relationships.
pub async fn related(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Query(query): Query<PageQuery>,
) -> Page {
    let window = Window::new(query.page, query.size);
    let page = match headed(&cdr, &credential, uid).await {
        Ok((party, header)) => {
            let read = relationship_page(&cdr, &credential, uid, &party, window).await;
            PartyPage {
                tab: Tab::Relationships,
                header: Part::Read { value: header },
                relationships: Some(Part::of("party relationships", read, |list| list)),
                details: None,
            }
        }
        Err(failure) => failed(Tab::Relationships, failure),
    };
    inertia::render("Party", props! { party => page })
}

/// `GET /parties/{uid}`: the party's details and versions.
pub async fn show(cdr: Inject<Cdr>, Signed(credential): Signed, Path(uid): Path<Uuid>) -> Page {
    let page = match headed(&cdr, &credential, uid).await {
        Ok((party, header)) => {
            let history = cdr.party_history(&credential, uid).await;
            PartyPage {
                tab: Tab::Details,
                relationships: None,
                details: Some(Details::of(
                    &party,
                    Part::of("party versions", history, |history| revisions(&history)),
                )),
                header: Part::Read { value: header },
            }
        }
        Err(failure) => failed(Tab::Details, failure),
    };
    inertia::render("Party", props! { party => page })
}

/// The page of a party whose read failed.
fn failed(tab: Tab, failure: Failure) -> PartyPage {
    PartyPage {
        tab,
        header: Part::Failed { failure },
        relationships: None,
        details: None,
    }
}

/// The party `uid`, or how its read failed: a party the CDR does not answer
/// is its `404`.
pub(crate) async fn read(cdr: &Cdr, credential: &Credential, uid: Uuid) -> Result<Party, Failure> {
    found(cdr.party_of_any_kind(credential, uid).await)
}

/// The party `uid` with its header, which names who performs a role.
async fn headed(cdr: &Cdr, credential: &Credential, uid: Uuid) -> Result<(Party, Header), Failure> {
    let party = read(cdr, credential, uid).await?;
    let performer = parts(&party).performer;
    let named = performer
        .map(|performer| object_id(id_text(&performer.id)).to_owned())
        .into_iter()
        .collect();
    let header = cdr
        .parties_of(credential, &named)
        .await
        .and_then(|read| Header::of(&party, &read));
    let header = found(header.map(Some))?;
    Ok((party, header))
}

/// What `answer` holds, or its failure: nothing is a `404`.
fn found<T>(answer: Result<Option<T>, CdrError>) -> Result<T, Failure> {
    match answer {
        Ok(Some(held)) => Ok(held),
        Ok(None) => Err(Failure {
            kind: FailureKind::Refused,
            status: Some(StatusCode::NOT_FOUND.as_u16()),
        }),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "party", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            Err(failure)
        }
    }
}

/// The page `window` of the relationships of `party` in both directions,
/// those it or another party holds and those stored on their own, the other
/// ends named. No party outside the page is read, since the CDR logs each one.
async fn relationship_page(
    cdr: &Cdr,
    credential: &Credential,
    uid: Uuid,
    party: &Party,
    window: Window,
) -> Result<RelationshipList, CdrError> {
    let holders = cdr.count_relationship_sources(credential, uid).await?;
    let slots = Slots::of(window, held(party), holders);
    let (sources, apart) = futures::future::try_join(
        cdr.relationship_sources(credential, uid, slots.sources),
        cdr.relationships_apart(credential, uid, slots.apart),
    )
    .await?;
    let own = own(party, slots.own);
    let uid = uid.to_string();
    let others: BTreeSet<String> = targets(&own)
        .into_iter()
        .chain(ends(&apart, &uid))
        .collect();
    let names = cdr.party_names(credential, &others).await?;
    Ok(RelationshipList {
        rows: relationships(&uid, &own, &sources, &apart, &names),
        index: window.index,
        size: window.size,
        more: u64::try_from(apart.len()).is_ok_and(|read| read == slots.apart.limit),
    })
}
