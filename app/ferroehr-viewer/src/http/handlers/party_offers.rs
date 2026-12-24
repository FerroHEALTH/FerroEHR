// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The search a form chooses a party with: `POST /parties/offers`.
//!
//! The term travels in the body and on to the CDR as a query parameter, and
//! the CDR writes each search to its access log. No term or name reaches a
//! log line here.

use std::collections::BTreeMap;

use futures::future::try_join_all;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::cdr::parties::{Listed, Narrowing, PartyKind};
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential, Failure};
use crate::views::parties::Row;
use crate::views::user::Signed;

/// The most parties of one kind a search offers.
const MOST_OFFERED: u16 = 8;

/// The routes of this module, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/parties/offers", offers);
}

/// What a form looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "camelCase")]
pub enum Sought {
    /// A party that performs a role: a person, an organisation, a group or
    /// an agent (RM `ROLE.performer`, an `ACTOR`).
    Actor,
    /// An organisation.
    Organisation,
    /// A person, who a membership makes a member.
    Person,
    /// What a person is a member of: a care team, or a unit of an
    /// organisation.
    Team,
    /// Any party, which a relationship joins to another (RM
    /// `PARTY_RELATIONSHIP`, demographic information model).
    Party,
}

impl Sought {
    /// The kinds of party that fit.
    fn kinds(self) -> &'static [PartyKind] {
        match self {
            Self::Actor => &[
                PartyKind::Person,
                PartyKind::Organisation,
                PartyKind::Group,
                PartyKind::Agent,
            ],
            Self::Organisation => &[PartyKind::Organisation],
            Self::Person => &[PartyKind::Person],
            Self::Team => &[PartyKind::Group, PartyKind::Organisation],
            Self::Party => &[
                PartyKind::Person,
                PartyKind::Organisation,
                PartyKind::Group,
                PartyKind::Role,
                PartyKind::Agent,
            ],
        }
    }
}

/// A search as a form posts it.
#[laravel::input]
#[validate(anyone)]
pub struct OfferQuery {
    /// A part of a name, or a whole identifier.
    #[validate(required.message("q"))]
    q: String,
    /// What the form looks for.
    #[validate(required.message("sought"))]
    sought: Sought,
}

impl std::fmt::Debug for OfferQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OfferQuery")
            .field("sought", &self.sought)
            .finish_non_exhaustive()
    }
}

/// The parties a search found, or how it failed.
#[derive(Debug, Serialize)]
pub struct Offers {
    /// The parties, each kind newest first.
    parties: Vec<Row>,
    /// How the search failed, when it did.
    failure: Option<Failure>,
}

impl Offers {
    /// The parties `found` with their roles' names, or how the search
    /// failed.
    pub(super) async fn of(
        cdr: &Cdr,
        credential: &Credential,
        found: Result<Vec<Listed>, CdrError>,
    ) -> Self {
        let found = match found {
            Ok(found) => found,
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "party offers", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                return Self {
                    parties: Vec::new(),
                    failure: Some(failure),
                };
            }
        };
        // NOTE: our own design, a role's name only describes an offer, so an offer stands without it.
        let names = match cdr.role_names(credential, &found).await {
            Ok(names) => names,
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "role names", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                BTreeMap::new()
            }
        };
        Self {
            parties: found
                .into_iter()
                .map(|party| Row::of(party, &names))
                .collect(),
            failure: None,
        }
    }
}

/// The newest parties of each of `kinds` whose name holds `term` or whose
/// identifier it is.
///
/// # Errors
/// Returns the error of the first read the CDR refused or failed.
pub(super) async fn found(
    cdr: &Cdr,
    credential: &Credential,
    term: &str,
    kinds: &[PartyKind],
) -> Result<Vec<Listed>, CdrError> {
    let reads = kinds.iter().map(|kind| async move {
        let narrowing = Narrowing {
            term: Some(term.trim().to_owned()),
            kind: Some(*kind),
            related: false,
        };
        let (aql, parameters) = narrowing.page(0, MOST_OFFERED);
        Listed::of(
            &cdr.query(credential, Scope::Population, &aql, &parameters)
                .await?,
        )
    });
    Ok(try_join_all(reads).await?.into_iter().flatten().collect())
}

/// `POST /parties/offers`: the parties of the sought kinds whose name holds
/// the term or whose identifier is it.
pub async fn offers(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(query): Valid<OfferQuery>,
) -> Json<Offers> {
    let found = found(&cdr, &credential, &query.q, query.sought.kinds()).await;
    Json(Offers::of(&cdr, &credential, found).await)
}
