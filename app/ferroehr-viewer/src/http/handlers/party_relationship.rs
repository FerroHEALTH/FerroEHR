// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Adding a relationship to a party: `POST /parties/{uid}/relationships`.
//!
//! A relationship is part of its source party (RM `PARTY.relationships`), so
//! an outgoing one is the next version of the party the page shows and an
//! incoming one the next version of the other party. No name or identifier
//! reaches a log line.

use axum::extract::Path;
use jiff::civil::Date;
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::lifecycle::chosen_or_kept;
use crate::cdr::parties::parts;
use crate::cdr::party_relate::{Period, related};
use crate::cdr::party_write::Referred;
use crate::cdr::{Cdr, CdrError};
use crate::http::handlers::party::read;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::user::Signed;

/// The routes of this module, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/parties/{uid}/relationships", add);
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

/// Whether `name` is what a person calls a membership, in English or in Dutch
/// and in any case.
///
/// The CDR counts a membership only when it is coded `member_of` (the draft
/// access control package, The Relationship Store), so one written as plain
/// text would stand in the list while the access policy knows nothing of it.
fn names_a_membership(name: &str) -> bool {
    ["member", "member of", "lid", "lid van"].contains(&name.to_lowercase().as_str())
}

/// `POST /parties/{uid}/relationships`: commits the relationship as the next
/// version of its source party and opens the party's relationships.
///
/// # Errors
/// Fails validation with `other` for an id that is no party id, with `name`
/// for a blank name or a membership, with `direction` for any other
/// direction and for a source party in a state its next version cannot keep,
/// with `to` for a last day before the first, and with `cdr` for a
/// refusal or failure of the CDR, the `412` of a source party saved in
/// between among them.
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
    if names_a_membership(name) {
        invalid!(name => "membership");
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
    let version = parts(&source)
        .uid
        .map(|id| id.value().parse::<VersionUid>());
    let Some(Ok(version)) = version else {
        invalid!(cdr => "unreadable");
    };
    let state = match cdr.party_state(&credential, &version).await {
        Ok(state) => state,
        Err(error) => return refused(&error),
    };
    // The next version keeps the state of the one it replaces, so a draft stays a draft.
    let Some(state) = chosen_or_kept(state, None) else {
        invalid!(direction => "lifecycle");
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
        .update_party(&credential, kind, &version, &party, state)
        .await
    {
        Ok(_) => {
            Ok(Redirect::to(format!("/parties/{uid}/relationships"))
                .with(NOTICE, "relationshipAdded"))
        }
        Err(error) => refused(&error),
    }
}

/// The form error for a call the CDR refused or did not answer, which is logged.
fn refused<T>(error: &CdrError) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write = "add a relationship", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    invalid!(cdr => failure.to_string());
}
