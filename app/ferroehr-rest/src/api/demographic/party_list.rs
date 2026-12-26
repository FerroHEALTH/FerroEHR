// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The DEMOGRAPHIC **party list** wire: a page of the parties the caller may
//! read, and a search of them by name or identifier, **our own extension**.
//!
//! The ITS-REST Demographic API reads one party by its id and publishes no
//! list. Each row carries what an application needs to tell one party from
//! another without a second read: its type (RM demographic `PARTY.type()`),
//! its own name when its identities hold one, its identifiers, the operations
//! a role grants, and the party that performs a role (`ROLE.performer`).
//!
//! The request is a `POST` so that no name or identifier is ever in a URL.
//! Each party a page discloses gets an access record of its own
//! ([`crate::system_log::served`]). A person's identifiers are masked to
//! their last four characters, except the ones that sign the person in.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the OpenAPI examples are written as JSON"
)]

use axum::response::Response;
use ferroehr::access_log::member::PartyClass;
use ferroehr::party_binding::card::Untold;
use ferroehr::party_binding::grants::operation::Operation;
use ferroehr::party_binding::summary::PartyIdentifier;
use ferroehr::privacy::masked;
use ferroehr::service::demographic::party_list::{
    Described, PartyEntry, PartyListRequest, PartyPage,
};
use ferroehr::service::demographic::types::PartyKind;
use http::StatusCode;
use openehr_its::rest::runtime::ApiError;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::{RequestParts, guarded_handler};
use crate::negotiate;
use crate::overview::error::RestError;
use crate::state::AppState;
use crate::system_log::served::AuditServedParties;

/// The most parties one page holds.
const MAX_LIMIT: u16 = 100;

/// The party list route, with **no ITS-REST contract** (module docs).
pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(party_list))
}

/// The RM class of a party, as the wire names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Class {
    /// `AGENT`.
    Agent,
    /// `GROUP`.
    Group,
    /// `ORGANISATION`.
    Organisation,
    /// `PERSON`.
    Person,
    /// `ROLE`.
    Role,
}

impl From<Class> for PartyKind {
    fn from(class: Class) -> Self {
        match class {
            Class::Agent => Self::Agent,
            Class::Group => Self::Group,
            Class::Organisation => Self::Organisation,
            Class::Person => Self::Person,
            Class::Role => Self::Role,
        }
    }
}

impl From<PartyKind> for Class {
    fn from(kind: PartyKind) -> Self {
        match kind {
            PartyKind::Agent => Self::Agent,
            PartyKind::Group => Self::Group,
            PartyKind::Organisation => Self::Organisation,
            PartyKind::Person => Self::Person,
            PartyKind::Role => Self::Role,
        }
    }
}

/// The request body, every member optional.
#[derive(serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Body {
    /// A part of a name, any case, or a whole identifier.
    search: Option<String>,
    /// One party, by its versioned object id.
    uid: Option<uuid::Uuid>,
    /// One kind of party.
    kind: Option<Class>,
    /// How many parties of the list come before the page.
    offset: u32,
    /// The most parties the page holds.
    limit: u16,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            search: None,
            kind: None,
            uid: None,
            offset: 0,
            limit: 25,
        }
    }
}

/// The answer.
#[derive(serde::Serialize)]
struct Answer {
    /// The parties, the newest commit first.
    parties: Vec<Entry>,
    /// How many parties the whole list holds.
    total: u64,
}

/// One identifier of a party.
#[derive(serde::Serialize)]
struct Identified {
    /// Who issued it.
    #[serde(skip_serializing_if = "Option::is_none")]
    issuer: Option<String>,
    /// Its type.
    #[serde(skip_serializing_if = "Option::is_none")]
    r#type: Option<String>,
    /// The identifier, all but its last characters masked when `masked`.
    id: String,
    /// Whether `id` is masked.
    masked: bool,
    /// Whether it signs the party in or names it as a client.
    account: bool,
}

/// What the list says of one party.
#[derive(serde::Serialize)]
struct Told {
    /// The party's versioned object id.
    uid: uuid::Uuid,
    /// Its RM class.
    kind: Class,
    /// The type of party (RM `PARTY.type()`).
    #[serde(skip_serializing_if = "Option::is_none")]
    r#type: Option<String>,
    /// Its own name.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// Why the name is absent, when the party holds one.
    #[serde(skip_serializing_if = "Option::is_none")]
    name_unknown: Option<Untold>,
    /// The parts of a name no text holds whole.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    name_parts: Vec<String>,
    /// Its identifiers, an account first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    identifiers: Vec<Identified>,
    /// The operations a role grants.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    grants: Vec<Operation>,
    /// Since when it is archived.
    #[serde(skip_serializing_if = "Option::is_none")]
    archived_at: Option<String>,
}

/// One row of the page.
#[derive(serde::Serialize)]
struct Entry {
    /// The party.
    #[serde(flatten)]
    party: Told,
    /// The party that performs it, for a role.
    #[serde(skip_serializing_if = "Option::is_none")]
    performer: Option<Told>,
    /// The roles it lists.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    roles: Vec<Told>,
    /// How many relationships the party itself holds.
    relationships: usize,
}

guarded_handler! {
    /// List the parties, or search them by name or identifier
    /// (`POST /demographic/party-list`).
    ///
    /// **Our own extension — no ITS-REST operation governs this** (module docs).
    #[utoipa::path(
        post, path = "/demographic/party-list", tag = "demographic-party",
        request_body(content = serde_json::Value,
                     description = "`{ \"search\": …, \"uid\": …, \"kind\": …, \
                                    \"offset\": …, \"limit\": … }`, every member optional: \
                                    a part of a name in any case or a whole identifier, \
                                    the versioned object id of one party, one kind of \
                                    party (`PERSON`, `ORGANISATION`, `GROUP`, `AGENT` or \
                                    `ROLE`), how many parties of the list come before the \
                                    page, 0 when absent, and the most parties the page \
                                    holds, 1 to 100, 25 when absent.",
                     example = json!({ "kind": "ROLE", "limit": 25 })),
        responses(
            (status = 200, description = "`{ \"parties\": [...], \"total\": … }`: the \
                                          parties the caller may read, the newest commit \
                                          first. Each has its `uid` and `kind`; its \
                                          `type`, the text of the party's `name` \
                                          attribute (RM `PARTY.type()`); and its own \
                                          `name`, the one its identities hold. A party \
                                          with neither `name` nor `name_unknown` has no \
                                          name of its own. `name_unknown` is `several` \
                                          for names of which no single one is legal, and \
                                          `parts` for a name no text holds whole, whose \
                                          texts are in `name_parts`. `identifiers` are \
                                          those of the party's details, the ones with \
                                          `account` first: they sign the party in or name \
                                          it as a client. Any other identifier of a \
                                          person is `masked` to its last four characters. \
                                          `grants` are the operation codes a role grants. \
                                          `performer` is the party a role is performed \
                                          by and `roles` are the roles a party lists, \
                                          each told as a row is; one the caller may not \
                                          read is left out. `relationships` counts those \
                                          the party itself holds, `archived_at` says \
                                          since when it is archived, and `total` counts \
                                          the parties of the whole list. The parties of \
                                          the operational policy are listed for an \
                                          administrator only.",
             body = serde_json::Value,
             example = json!({ "parties": [
                 { "uid": "8849182c-82ad-4088-a07f-48ead4180515", "kind": "ROLE",
                   "type": "hold_scopes", "name": "hold_scopes",
                   "grants": ["hold_scopes"],
                   "performer": {
                       "uid": "7d44b88c-4199-4bad-97dc-d78268e01398", "kind": "PERSON",
                       "type": "Healthcare professional", "name": "Ada Example",
                       "identifiers": [{ "issuer": "urn:example:basic-user",
                           "type": "login", "id": "ada", "masked": false,
                           "account": true }] },
                   "relationships": 0 }
             ], "total": 1 })),
            (status = 400, description = "The body is not the object above, or `limit` is \
                                          outside 1 to 100.",
             body = serde_json::Value),
            (status = 401, description = "Unauthenticated (auth enabled, no valid \
                                          principal).",
             body = serde_json::Value),
            (status = 403, description = "The caller does not reach the DEMOGRAPHIC API.",
             body = serde_json::Value),
            (status = 415, description = "The body is not `application/json`.",
             body = serde_json::Value)
        )
    )]
    party_list => list
}

/// The `party_list` operation.
async fn list(state: AppState, parts: RequestParts) -> Result<Response, RestError> {
    let body: Body = negotiate::decode::typed_json(&parts.headers, &parts.body, "party list")?;
    if !(1..=MAX_LIMIT).contains(&body.limit) {
        return Err(ApiError::BadRequest("`limit` must be 1 to 100".to_owned()).into());
    }
    let page = state
        .backend()
        .party_list(&PartyListRequest {
            search: body
                .search
                .map(|search| search.trim().to_owned())
                .filter(|search| !search.is_empty()),
            uid: body.uid,
            kind: body.kind.map(PartyKind::from),
            offset: body.offset,
            limit: body.limit,
        })
        .await?;
    let disclosed: Vec<(uuid::Uuid, PartyClass)> = page
        .entries
        .iter()
        .flat_map(|entry| {
            std::iter::once(&entry.party)
                .chain(&entry.performer)
                .chain(&entry.roles)
        })
        .map(|party| (party.id, PartyClass::from(party.kind)))
        .collect();
    let mut response = negotiate::body::respond(&parts.headers, StatusCode::OK, &answer(page));
    AuditServedParties::add(&mut response, disclosed);
    Ok(response)
}

/// The answer of `page`.
fn answer(page: PartyPage) -> Answer {
    Answer {
        parties: page
            .entries
            .into_iter()
            .map(|entry: PartyEntry| Entry {
                relationships: entry.party.summary.relationships,
                party: told(entry.party),
                performer: entry.performer.map(told),
                roles: entry.roles.into_iter().map(told).collect(),
            })
            .collect(),
        total: page.total,
    }
}

/// What the wire says of `party`.
fn told(party: Described) -> Told {
    let person = party.kind == PartyKind::Person;
    let summary = party.summary;
    Told {
        uid: party.id,
        kind: party.kind.into(),
        r#type: summary.r#type,
        name: summary.name,
        name_unknown: summary.untold,
        name_parts: summary.name_parts,
        identifiers: summary
            .identifiers
            .into_iter()
            .map(|identifier| identified(identifier, person))
            .collect(),
        grants: summary.grants,
        archived_at: party.archived_at.map(|at| at.to_string()),
    }
}

/// `identifier` as the wire shows it: masked for a `person`, unless it is an
/// account.
fn identified(identifier: PartyIdentifier, person: bool) -> Identified {
    let hidden = person && !identifier.account;
    Identified {
        issuer: identifier.issuer,
        r#type: identifier.r#type,
        id: if hidden {
            masked(&identifier.id)
        } else {
            identifier.id
        },
        masked: hidden,
        account: identifier.account,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(account: bool) -> PartyIdentifier {
        PartyIdentifier {
            issuer: Some("urn:example:issuer".to_owned()),
            r#type: None,
            id: "SYN-2210".to_owned(),
            account,
        }
    }

    #[test]
    fn a_persons_identifier_is_masked_and_an_account_is_not() {
        let patient = identified(held(false), true);
        assert_eq!((patient.id.as_str(), patient.masked), ("****2210", true));
        let login = identified(held(true), true);
        assert_eq!((login.id.as_str(), login.masked), ("SYN-2210", false));
    }

    #[test]
    fn an_identifier_of_a_party_that_is_no_person_is_shown_whole() {
        let provider = identified(held(false), false);
        assert_eq!((provider.id.as_str(), provider.masked), ("SYN-2210", false));
    }
}
