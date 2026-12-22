// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party form: `GET /parties/new` and `POST /parties/new` add a party,
//! `GET /parties/{uid}/edit` and `PUT /parties/{uid}` save its next version.
//!
//! The path holds the party's versioned-object id, an id the CDR mints; the
//! identifier the form posts travels only in the body. A refusal comes back
//! to the form as the `cdr` error, a version that is no longer the latest as
//! the `version` error. No identifier reaches a log line.

use axum::extract::Path;
use http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use uuid::Uuid;

use crate::cdr::parties::{Listed, Narrowing, PartyKind, parts};
use crate::cdr::party_write::{Referred, Unwritable, Written, edited, new_party};
use crate::cdr::{Cdr, CdrError, Credential};
use crate::http::handlers::party::read;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::part::Part;
use crate::views::party_form::{Choice, Draft, PartyForm};
use crate::views::user::Signed;

/// The routes of this module's pages, inside the signed-in group of [`crate::routes::web`].
pub fn routes(route: &mut Router) {
    route.get("/parties/new", new);
    route.post("/parties/new", create);
    route.get("/parties/{uid}/edit", edit);
    route.put("/parties/{uid}", update);
}

/// The most parties "part of" chooses among, of each kind.
const MOST_CHOICES: u16 = 100;

/// A party as the form posts it.
#[laravel::input]
#[serde(rename_all = "camelCase")]
#[validate(anyone)]
pub struct PartyInput {
    /// Its kind, which a new party names and an edit keeps.
    kind: Option<String>,
    /// Its name.
    #[validate(required.message("name"), max_length(200).message("nameLength"))]
    name: String,
    /// Its type.
    kind_text: Option<String>,
    /// Who issued its identifier.
    issuer: Option<String>,
    /// Its identifier; empty keeps a person's stored one.
    identifier: Option<String>,
    /// Its address.
    address: Option<String>,
    /// The party it is part of, or for a role the actor that performs it.
    part_of: Option<String>,
    /// That party's kind.
    part_of_kind: Option<String>,
    /// The version the form was drawn from, the one an edit replaces.
    version: Option<String>,
}

impl std::fmt::Debug for PartyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartyInput")
            .field("kind", &self.kind)
            .field("identifier", &self.identifier.is_some())
            .finish_non_exhaustive()
    }
}

/// `text` trimmed, `None` when nothing is left.
fn given(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

impl PartyInput {
    /// The parts the form posted.
    ///
    /// # Errors
    /// Fails validation with `partOf` for a party named without its kind.
    fn written(self) -> laravel::Result<Written> {
        let named = given(self.part_of).map(|uid| {
            let kind = self.part_of_kind.as_deref().and_then(PartyKind::of_class);
            (Uuid::parse_str(&uid).ok(), kind)
        });
        let part_of = match named {
            Some((Some(uid), Some(kind))) => Some(Referred {
                uid: HierObjectId::from(uid),
                kind,
            }),
            None => None,
            Some(_) => invalid!(partOf => "partOf"),
        };
        Ok(Written {
            name: self.name.trim().to_owned(),
            kind_text: given(self.kind_text),
            issuer: given(self.issuer),
            identifier: given(self.identifier),
            address: given(self.address),
            part_of,
        })
    }
}

/// The first `most` parties `narrowing` keeps, as a form chooses among them.
pub(crate) async fn choices(
    cdr: &Cdr,
    credential: &Credential,
    narrowing: &Narrowing,
    most: u16,
) -> Part<Vec<Choice>> {
    let (query, parameters) = narrowing.page(0, most);
    let read = cdr
        .query(credential, &query, &parameters)
        .await
        .and_then(|set| Listed::of(&set));
    Part::of("party choices", read, Choice::of)
}

/// The form with the choices of "part of" and `draft`.
async fn form(
    cdr: &Cdr,
    credential: &Credential,
    uid: Option<Uuid>,
    draft: Option<Part<Draft>>,
) -> Page {
    let of = |kind| Narrowing {
        kind: Some(kind),
        ..Narrowing::default()
    };
    let (organisations, persons) = (of(PartyKind::Organisation), of(PartyKind::Person));
    let (organisations, persons) = futures::future::join(
        choices(cdr, credential, &organisations, MOST_CHOICES),
        choices(cdr, credential, &persons, MOST_CHOICES),
    )
    .await;
    let form = PartyForm {
        uid: uid.map(|uid| uid.to_string()),
        draft,
        organisations,
        persons,
    };
    inertia::render("PartyForm", props! { form => form })
}

/// `GET /parties/new`: the form of a new party.
pub async fn new(cdr: Inject<Cdr>, Signed(credential): Signed) -> Page {
    form(&cdr, &credential, None, None).await
}

/// `GET /parties/{uid}/edit`: the form of the party's next version.
pub async fn edit(cdr: Inject<Cdr>, Signed(credential): Signed, Path(uid): Path<Uuid>) -> Page {
    let draft = match read(&cdr, &credential, uid).await {
        Ok((party, _)) => Part::Read {
            value: Draft::of(&party),
        },
        Err(failure) => Part::Failed { failure },
    };
    form(&cdr, &credential, Some(uid), Some(draft)).await
}

/// `POST /parties/new`: creates the party, then writes "part of" into it,
/// and opens its page.
///
/// # Errors
/// Fails validation with `kind` for a party of no kind, with `partOf` for a
/// role that names no actor, and with `cdr` for a refusal or failure of the
/// CDR.
pub async fn create(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Valid(input): Valid<PartyInput>,
) -> laravel::Result<Redirect> {
    let Some(kind) = input.kind.as_deref().and_then(PartyKind::of_class) else {
        invalid!(kind => "kind");
    };
    let written = input.written()?;
    let party = match new_party(kind, &written) {
        Ok(party) => party,
        Err(error) => return unwritable(error),
    };
    let created = match cdr.create_party(&credential, kind, &party).await {
        Ok(created) => created,
        Err(error) => return refused(&error, "create a party"),
    };
    let Some(version) = parts(&created).uid.map(|uid| uid.value().to_owned()) else {
        return refused(&CdrError::Shape, "create a party");
    };
    let Some(uid) = version
        .split("::")
        .next()
        .and_then(|id| Uuid::parse_str(id).ok())
    else {
        return refused(&CdrError::Shape, "create a party");
    };
    if kind != PartyKind::Role && written.part_of.is_some() {
        let source = Referred {
            uid: HierObjectId::from(uid),
            kind,
        };
        let related = match edited(created, &source, &written) {
            Ok(related) => related,
            Err(error) => return unwritable(error),
        };
        if let Err(error) = cdr
            .update_party(&credential, kind, &uid.to_string(), &version, &related)
            .await
        {
            let failure = error.failure();
            tracing::warn!(write = "add a party's part of", kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
            return Ok(Redirect::to(format!("/parties/{uid}/edit")).with(NOTICE, "partOfRefused"));
        }
    }
    Ok(Redirect::to(format!("/parties/{uid}")).with(NOTICE, "partyCreated"))
}

/// `PUT /parties/{uid}`: saves the posted parts as the version after the
/// one the form was drawn from, keeping every part it does not hold.
///
/// # Errors
/// Fails validation with `version` when a newer version was saved since the
/// form was drawn, with `partOf` for a role that names no actor, and with
/// `cdr` for any other refusal or failure of the CDR.
pub async fn update(
    cdr: Inject<Cdr>,
    Signed(credential): Signed,
    Path(uid): Path<Uuid>,
    Valid(input): Valid<PartyInput>,
) -> laravel::Result<Redirect> {
    let Some(version) = given(input.version.clone()) else {
        invalid!(version => "version");
    };
    let written = input.written()?;
    let current = match read(&cdr, &credential, uid).await {
        Ok((party, _)) => party,
        Err(failure) => invalid!(cdr => failure.to_string()),
    };
    let kind = parts(&current).class;
    let source = Referred {
        uid: HierObjectId::from(uid),
        kind,
    };
    let party = match edited(current, &source, &written) {
        Ok(party) => party,
        Err(error) => return unwritable(error),
    };
    match cdr
        .update_party(&credential, kind, &uid.to_string(), &version, &party)
        .await
    {
        Ok(_) => Ok(Redirect::to(format!("/parties/{uid}/details")).with(NOTICE, "partySaved")),
        Err(error) => refused(&error, "save a party"),
    }
}

/// The form error for parts the form cannot write.
fn unwritable<T>(error: Unwritable) -> laravel::Result<T> {
    if error == Unwritable::NoPerformer {
        invalid!(partOf => "performer");
    }
    invalid!(cdr => "details");
}

/// The form error for a write the CDR refused: a `412` is a newer version
/// saved since the form was drawn, anything else the failure's code.
fn refused<T>(error: &CdrError, write: &'static str) -> laravel::Result<T> {
    let failure = error.failure();
    tracing::warn!(write, kind = ?failure.kind, status = ?failure.status, "a write to the CDR failed");
    if error.refused() == Some(StatusCode::PRECONDITION_FAILED) {
        invalid!(version => "stale");
    }
    invalid!(cdr => failure.to_string());
}
