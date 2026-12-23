// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Giving a role of the access policy to a party, and the search for the
//! party it goes to. Where the dialog sits is our own design.

use laravel::prelude::*;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::give::{CREATION, Gift};
use crate::cdr::parties::{Listed, Narrowing, PartyKind};
use crate::cdr::query::Scope;
use crate::cdr::status::audit_details;
use crate::cdr::{Cdr, Failure};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::user::Signed;

/// The most parties one search offers.
const MOST_OFFERED: u16 = 8;

/// A search for the party a role goes to.
#[laravel::input]
#[validate(anyone)]
pub struct ActorQuery {
    /// A part of a name, or a whole identifier.
    #[validate(required.message("q"))]
    q: String,
}

impl std::fmt::Debug for ActorQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActorQuery").finish_non_exhaustive()
    }
}

/// One party a role may go to: a person, an organisation, a group or an
/// agent.
#[derive(Serialize)]
pub struct Actor {
    /// Its versioned-object id.
    id: String,
    /// Its name.
    name: Option<String>,
    /// Its kind.
    kind: ActorKind,
}

impl std::fmt::Debug for Actor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Actor")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The parties a search found, or how it failed.
#[derive(Debug, Serialize)]
pub struct Actors {
    /// The parties, newest first.
    actors: Vec<Actor>,
    /// How the search failed, when it did.
    failure: Option<Failure>,
}

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.post("/access-policy/grants", give);
    route.post("/access-policy/actors", actors);
}

/// `POST /access-policy/actors`: the parties whose name holds the term or
/// whose identifier is it, roles left out, since a role is performed by an
/// actor.
pub async fn actors(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(query): Valid<ActorQuery>,
) -> Json<Actors> {
    let narrowing = Narrowing {
        term: Some(query.q.trim().to_owned()),
        kind: None,
        related: false,
    };
    let (aql, parameters) = narrowing.page(0, MOST_OFFERED);
    Json(
        match cdr
            .query(&credential, Scope::Population, &aql, &parameters)
            .await
            .and_then(|set| Listed::of(&set))
        {
            Ok(listed) => Actors {
                actors: listed
                    .into_iter()
                    .filter_map(|party| {
                        let kind = match party.kind? {
                            PartyKind::Person => ActorKind::Person,
                            PartyKind::Organisation => ActorKind::Organisation,
                            PartyKind::Group => ActorKind::Group,
                            PartyKind::Agent => ActorKind::Agent,
                            PartyKind::Role => return None,
                        };
                        Some(Actor {
                            id: party.uid,
                            name: party.name,
                            kind,
                        })
                    })
                    .collect(),
                failure: None,
            },
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "actors", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                Actors {
                    actors: Vec::new(),
                    failure: Some(failure),
                }
            }
        },
    )
}

/// The kind of party that performs a role: an actor (RM `ROLE.performer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActorKind {
    /// `PERSON`.
    Person,
    /// `ORGANISATION`.
    Organisation,
    /// `GROUP`.
    Group,
    /// `AGENT`.
    Agent,
}

impl From<ActorKind> for PartyKind {
    fn from(kind: ActorKind) -> Self {
        match kind {
            ActorKind::Person => Self::Person,
            ActorKind::Organisation => Self::Organisation,
            ActorKind::Group => Self::Group,
            ActorKind::Agent => Self::Agent,
        }
    }
}

/// A role given to a party, as the dialog posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct GiveInput {
    /// The role whose grants are given.
    #[validate(required.message("role"))]
    role: Uuid,
    /// The party that performs it.
    #[validate(required.message("to"))]
    to: Uuid,
    /// The party's kind.
    #[validate(required.message("kind"))]
    kind: ActorKind,
    /// The first day the role holds.
    #[validate(required.message("from"))]
    from: jiff::civil::Date,
    /// The last day it holds, open when empty.
    until: Option<jiff::civil::Date>,
    /// Why the role is given, kept in the access policy's audit.
    #[validate(required.message("reason"))]
    reason: String,
}

impl std::fmt::Debug for GiveInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GiveInput")
            .field("role", &self.role)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// `POST /access-policy/grants`: gives a role to a party and goes to the
/// grants.
///
/// # Errors
/// Fails validation with `until` for a last day before the first, `reason` for a reason no header carries, and
/// `cdr`, the failure's code, when the CDR refuses or fails the read or the
/// creation.
pub async fn give(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<GiveInput>,
) -> laravel::Result<Redirect> {
    if input.until.is_some_and(|until| until < input.from) {
        invalid!(until => "until");
    }
    let Ok(audit) = audit_details(CREATION, input.reason.trim()) else {
        invalid!(reason => "reasonText");
    };
    let gift = Gift {
        role: input.role,
        to: input.to,
        kind: input.kind.into(),
        from: input.from,
        until: input.until,
        audit: &audit,
    };
    match cdr.give_role(&credential, &gift).await {
        Ok(()) => Ok(Redirect::to("/access-policy/grants").with(NOTICE, "grantGiven")),
        Err(error) => {
            let failure = error.failure();
            tracing::warn!(write = "give a role", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            invalid!(cdr => failure.to_string());
        }
    }
}
