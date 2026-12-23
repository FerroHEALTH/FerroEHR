// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party's page: `GET /parties/{uid}` shows its details and versions,
//! `GET /parties/{uid}/relationships` a page of its relationships and
//! `GET /parties/{uid}/care` a page of the patients it cares for.
//!
//! A relationship can name a patient, whom the CDR then logs, so the page
//! opens on the details and reads a relationship only on the tab that shows
//! it (Regulation (EU) 2016/679 Art. 5(1)(c), data minimisation).
//!
//! The path holds the party's versioned-object id, an id the CDR mints. The
//! CDR writes every read to its access log under the user's own credential.

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::{Path, Query};
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use openehr_rm::v1_2::demographic::party::Party;
use uuid::Uuid;

use crate::cdr::parties::Listed;
use crate::cdr::{Cdr, CdrError, Credential, Failure, FailureKind};
use crate::http::handlers::care_one::cdr_day;
use crate::http::handlers::patients::PageQuery;
use crate::views::composition::revisions;
use crate::views::part::Part;
use crate::views::party::{
    Details, Header, PartyPage, RelationshipList, Slots, Tab, ends, held, own, relationships,
    targets,
};
use crate::views::party_care::{CareList, Row, members, source_of, team_of};
use crate::views::patients::Window;
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/parties/{uid}", show);
    route.get("/parties/{uid}/relationships", related);
    route.get("/parties/{uid}/care", care);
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
    let page = match read(&cdr, &credential, uid).await {
        Ok((party, header)) => {
            let read = relationship_page(&cdr, &credential, uid, &party, window).await;
            PartyPage {
                relationships: Some(Part::of("party relationships", read, |list| list)),
                ..PartyPage::new(Tab::Relationships, Part::Read { value: header })
            }
        }
        Err(failure) => PartyPage::new(Tab::Relationships, Part::Failed { failure }),
    };
    inertia::render("Party", props! { party => page })
}

/// `GET /parties/{uid}`: the party's details and versions.
pub async fn show(cdr: Inject<Cdr>, Signed(credential): Signed, Path(uid): Path<Uuid>) -> Page {
    let page = match read(&cdr, &credential, uid).await {
        Ok((party, header)) => {
            let history = cdr.party_history(&credential, uid).await;
            PartyPage {
                details: Some(Details::of(
                    &party,
                    Part::of("party versions", history, |history| revisions(&history)),
                )),
                ..PartyPage::new(Tab::Details, Part::Read { value: header })
            }
        }
        Err(failure) => PartyPage::new(Tab::Details, Part::Failed { failure }),
    };
    inertia::render("Party", props! { party => page })
}

/// `GET /parties/{uid}/care`: a page of the care relationships that reach
/// the party as carer today.
pub async fn care(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Query(query): Query<PageQuery>,
) -> Page {
    let window = Window::new(query.page, query.size);
    let page = match read(&cdr, &credential, uid).await {
        Ok((_, header)) => {
            let read = reached(&cdr, &credential, uid, window).await;
            PartyPage {
                care: Some(Part::of("party care", read, |list| list)),
                ..PartyPage::new(Tab::Care, Part::Read { value: header })
            }
        }
        Err(failure) => PartyPage::new(Tab::Care, Part::Failed { failure }),
    };
    inertia::render("Party", props! { party => page })
}

/// The page `window` of the care relationships that reach the party `uid`,
/// each patient and team read, and each team's members counted.
async fn reached(
    cdr: &Cdr,
    credential: &Credential,
    uid: Uuid,
    window: Window,
) -> Result<CareList, CdrError> {
    let offset = window.index.saturating_mul(u32::from(window.size));
    let relationships = cdr
        .care_reaching(credential, uid, offset, window.size)
        .await?;
    let teams: BTreeSet<&str> = relationships.iter().filter_map(team_of).collect();
    let ids: BTreeSet<String> = relationships
        .iter()
        .map(source_of)
        .chain(teams.iter().copied())
        .map(str::to_owned)
        .collect();
    let on = cdr_day();
    let counts = futures::future::try_join_all(teams.into_iter().map(|team| async move {
        let memberships = cdr.memberships(credential, team).await?;
        Ok::<_, CdrError>((team.to_owned(), members(&memberships, on).len()))
    }));
    let (parties, counts) =
        futures::future::try_join(cdr.parties_of(credential, &ids), counts).await?;
    let counts: BTreeMap<String, usize> = counts.into_iter().collect();
    Ok(CareList {
        more: relationships.len() >= usize::from(window.size),
        rows: relationships
            .iter()
            .map(|relationship| Row::of(relationship, &parties, &counts))
            .collect(),
        index: window.index,
        size: window.size,
    })
}

/// The party `uid` and its header, or how its read failed: a party the CDR
/// does not answer is its `404`.
pub(crate) async fn read(
    cdr: &Cdr,
    credential: &Credential,
    uid: Uuid,
) -> Result<(Party, Header), Failure> {
    let found = cdr
        .party_of_any_kind(credential, uid)
        .await
        .and_then(|party| {
            party
                .map(|party| Listed::of_party(&party).map(|listed| (party, listed)))
                .transpose()
        });
    match found {
        Ok(Some((party, listed))) => {
            let header = Header::of(&party, listed);
            Ok((party, header))
        }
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
