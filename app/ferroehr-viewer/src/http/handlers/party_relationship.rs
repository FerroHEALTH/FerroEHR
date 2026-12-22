// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Adding a relationship to a party: `POST /parties/choices` answers the
//! parties a search finds for the dialog's picker, and
//! `POST /parties/{uid}/relationships` commits the relationship.
//!
//! A relationship is part of its source party (RM `PARTY.relationships`), so
//! an outgoing one is the next version of the party the page shows and an
//! incoming one the next version of the other party. The search term travels
//! only in a body, and no name or identifier reaches a log line.

use axum::Json;
use axum::extract::Path;
use jiff::civil::Date;
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use uuid::Uuid;

use crate::cdr::Cdr;
use crate::cdr::parties::{Narrowing, parts};
use crate::cdr::party_write::{Period, Referred, related};
use crate::http::handlers::party::read;
use crate::http::handlers::party_form::choices;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::party_form::Choice;
use crate::views::user::Signed;

/// The routes of this module, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/parties/choices", search);
    route.post("/parties/{uid}/relationships", add);
}

/// The most parties one search offers.
const MOST_FOUND: u16 = 8;

/// A search of the picker.
#[laravel::input]
#[validate(anyone)]
pub struct ChoiceInput {
    /// A part of a name, or a whole identifier.
    q: Option<String>,
}

impl std::fmt::Debug for ChoiceInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChoiceInput")
            .field("q", &self.q.is_some())
            .finish()
    }
}

/// `POST /parties/choices`: the first parties the term finds, by name, kind
/// and id; none for an empty term.
pub async fn search(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<ChoiceInput>,
) -> Json<Part<Vec<Choice>>> {
    let term = input.q.unwrap_or_default().trim().to_owned();
    if term.is_empty() {
        return Json(Part::Read { value: Vec::new() });
    }
    let narrowing = Narrowing {
        term: Some(term),
        ..Narrowing::default()
    };
    Json(choices(&cdr, &credential, &narrowing, MOST_FOUND).await)
}

/// A relationship as the dialog posts it.
#[laravel::input]
#[validate(anyone)]
pub struct RelationshipInput {
    /// The versioned-object id of the other party.
    #[validate(required.message("other"))]
    other: String,
    /// Its name.
    #[validate(required.message("name"), max_length(200).message("nameLength"))]
    name: String,
    /// `outgoing` from the page's party, or `incoming` to it.
    #[validate(required.message("direction"))]
    direction: String,
    /// The first day it holds.
    from: Option<Date>,
    /// The last day it holds.
    to: Option<Date>,
}

impl std::fmt::Debug for RelationshipInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelationshipInput")
            .field("direction", &self.direction)
            .finish_non_exhaustive()
    }
}

/// `POST /parties/{uid}/relationships`: commits the relationship as the next
/// version of its source party and opens the party's relationships.
///
/// # Errors
/// Fails validation with `other` for an id that is no party id, with `name`
/// for a blank name, with `direction` for any other direction, with `to` for
/// a last day before the first, and with `cdr` for a refusal or failure of
/// the CDR, the `412` of a source party saved in between among them.
pub async fn add(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Valid(input): Valid<RelationshipInput>,
) -> laravel::Result<Redirect> {
    let Ok(other) = Uuid::parse_str(&input.other) else {
        invalid!(other => "other");
    };
    let name = input.name.trim();
    if name.is_empty() {
        invalid!(name => "name");
    }
    let (source_id, target_id) = match input.direction.as_str() {
        "outgoing" => (uid, other),
        "incoming" => (other, uid),
        _ => invalid!(direction => "direction"),
    };
    if let (Some(from), Some(to)) = (input.from, input.to)
        && to < from
    {
        invalid!(to => "period");
    }
    let (source, target) = futures::future::join(
        read(&cdr, &credential, source_id),
        read(&cdr, &credential, target_id),
    )
    .await;
    let (source, target) = match (source, target) {
        (Ok((source, _)), Ok((target, _))) => (source, target),
        (Err(failure), _) | (_, Err(failure)) => invalid!(cdr => failure.to_string()),
    };
    let kind = parts(&source).class;
    let Some(version) = parts(&source).uid.map(|id| id.value().to_owned()) else {
        invalid!(cdr => "unreadable");
    };
    let party = related(
        source,
        &Referred {
            uid: HierObjectId::from(source_id),
            kind,
        },
        &Referred {
            uid: HierObjectId::from(target_id),
            kind: parts(&target).class,
        },
        name,
        Period {
            from: input.from,
            to: input.to,
        },
    );
    match cdr
        .update_party(&credential, kind, &source_id.to_string(), &version, &party)
        .await
    {
        Ok(_) => Ok(Redirect::to(format!("/parties/{uid}")).with(NOTICE, "relationshipAdded")),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "add a relationship", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    }
}
