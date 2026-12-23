// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parties a dialog's search offers:
//! `POST /patients/{ehr_id}/care/offers`.
//!
//! The term travels in the body and on to the CDR as a query parameter, and
//! the CDR writes each search to its access log. No term or name reaches a
//! log line here.

use axum::extract::Path;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::care::subject_of;
use crate::cdr::parties::{Listed, PartyKind};
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::party_offers::{Offers, found};
use crate::views::user::Signed;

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

/// The parties `sought` whose name holds `term` or whose identifier it is,
/// without the subject of the record `ehr_id`.
async fn find(
    cdr: &Cdr,
    credential: &Credential,
    ehr_id: Uuid,
    term: &str,
    sought: Sought,
) -> Result<Vec<Listed>, CdrError> {
    let subject = match sought {
        Sought::Carer => subject_of(&cdr.ehr_status(credential, ehr_id).await?),
        Sought::Provider => None,
    };
    let mut found = found(cdr, credential, term, sought.kinds()).await?;
    found.retain(|party| subject.as_ref().is_none_or(|subject| !subject.names(party)));
    Ok(found)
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
    let found = find(&cdr, &credential, ehr_id, &query.q, query.sought).await;
    Json(Offers::of(&cdr, &credential, found).await)
}
