// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parties a dialog's search offers:
//! `POST /patients/{ehr_id}/care/offers`.
//!
//! The term travels in the body and on to the CDR as a query parameter, and
//! the CDR writes each search to its access log. No term or name reaches a
//! log line here.

use std::collections::BTreeMap;

use axum::extract::Path;
use futures::future::try_join_all;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::care::subject_of;
use crate::cdr::parties::{Listed, Narrowing, PartyKind};
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential, Failure};
use crate::views::parties::Row;
use crate::views::user::Signed;

/// The most parties of one kind a search offers.
const MOST_OFFERED: u16 = 8;

/// The routes of this module, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/patients/{ehr_id}/care/offers", offers);
}

/// What the dialog looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "camelCase")]
pub enum Sought {
    /// A carer: a person, a group or an organisation.
    Carer,
    /// A healthcare provider: an organisation.
    Provider,
}

impl Sought {
    /// The kinds of party that fit.
    fn kinds(self) -> &'static [PartyKind] {
        match self {
            Self::Carer => &[PartyKind::Person, PartyKind::Group, PartyKind::Organisation],
            Self::Provider => &[PartyKind::Organisation],
        }
    }
}

/// A search as the dialog posts it.
#[laravel::input]
#[validate(anyone)]
pub struct OfferQuery {
    /// A part of a name, or a whole identifier.
    #[validate(required.message("q"))]
    q: String,
    /// What the dialog looks for.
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

/// The parties `sought` whose name or identifier `term` matches, with their
/// roles' names and without the subject of the record `ehr_id`.
async fn find(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    term: &str,
    sought: Sought,
) -> Result<Vec<Row>, CdrError> {
    let subject = match sought {
        Sought::Carer => subject_of(&cdr.ehr_status(credential, ehr_id).await?),
        Sought::Provider => None,
    };
    let reads = sought.kinds().iter().map(|kind| async move {
        let narrowing = Narrowing {
            term: Some(term.to_owned()),
            kind: Some(*kind),
            related: false,
        };
        let (aql, parameters) = narrowing.page(0, MOST_OFFERED);
        Listed::of(
            &cdr.query(credential, Scope::Population, &aql, &parameters)
                .await?,
        )
    });
    let found: Vec<Listed> = try_join_all(reads)
        .await?
        .into_iter()
        .flatten()
        .filter(|party| subject.as_ref().is_none_or(|subject| !subject.names(party)))
        .collect();
    // NOTE: our own design, a role's name only describes an offer, so an offer stands without it.
    let names = match cdr.role_names(credential, &found).await {
        Ok(names) => names,
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(read = "role names", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
            BTreeMap::new()
        }
    };
    Ok(found
        .into_iter()
        .map(|party| Row::of(party, &names))
        .collect())
}

/// `POST /patients/{ehr_id}/care/offers`: the parties of the sought kinds
/// whose name holds the term or whose identifier is it, the record's own
/// subject left out.
pub async fn offers(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(ehr_id): Path<Uuid>,
    Valid(query): Valid<OfferQuery>,
) -> Json<Offers> {
    Json(
        match find(&cdr, &credential, ehr_id, query.q.trim(), query.sought).await {
            Ok(parties) => Offers {
                parties,
                failure: None,
            },
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "party offers", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                Offers {
                    parties: Vec::new(),
                    failure: Some(failure),
                }
            }
        },
    )
}
