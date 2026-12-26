// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list's read: a page of the parties the user may read.
//!
//! Each is told by its type, its own name, what identifies it, what it grants
//! and whose role it is (the CDR's `POST {extensions}/demographic/party-list`,
//! its own extension).
//!
//! The search travels in the body, so no name or identifier is in a request
//! line. The CDR writes every party a page names to its access log.

use std::fmt;

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::parties::PartyKind;
use crate::cdr::patients::NameUnknown;
use crate::cdr::{Cdr, CdrError, Credential};

/// What a page of the list asks the CDR for.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct PartyQuery {
    /// A part of a name, or a whole identifier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// One party, by its versioned-object id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uid: Option<Uuid>,
    /// One kind, every kind when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<PartyKind>,
    /// The parties of the list before the page.
    pub offset: u32,
    /// The most parties the page holds.
    pub limit: u16,
}

impl fmt::Debug for PartyQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartyQuery")
            .field("search", &self.search.is_some())
            .field("uid", &self.uid)
            .field("kind", &self.kind)
            .field("offset", &self.offset)
            .field("limit", &self.limit)
            .finish()
    }
}

/// One identifier of a party.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Identified {
    /// Who issued it.
    pub issuer: Option<String>,
    /// The identifier, its last characters alone when `masked`.
    pub id: String,
    /// Whether the CDR masked it.
    pub masked: bool,
}

impl fmt::Debug for Identified {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identified")
            .field("masked", &self.masked)
            .finish_non_exhaustive()
    }
}

/// What the CDR says of one party.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Described {
    /// The party's versioned-object id.
    pub uid: String,
    /// Its kind.
    pub kind: PartyKind,
    /// The type of party (RM `PARTY.type()`).
    pub r#type: Option<String>,
    /// Its own name.
    pub name: Option<String>,
    /// Why the name is absent, when the party holds one.
    pub name_unknown: Option<NameUnknown>,
    /// The parts of a name no text holds whole.
    #[serde(default)]
    pub name_parts: Vec<String>,
    /// Its identifiers, one that signs it in first.
    #[serde(default)]
    pub identifiers: Vec<Identified>,
    /// The codes of the operations a role grants.
    #[serde(default)]
    pub grants: Vec<String>,
    /// Since when it is archived.
    pub archived_at: Option<String>,
}

impl fmt::Debug for Described {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Described")
            .field("uid", &self.uid)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// One row of the page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Entry {
    /// The party.
    #[serde(flatten)]
    pub party: Described,
    /// The party that performs a role, when the user may read it.
    pub performer: Option<Described>,
    /// The roles it lists.
    #[serde(default)]
    pub roles: Vec<Described>,
    /// The relationships the party itself holds.
    pub relationships: usize,
}

/// A page of the list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PartyList {
    /// The parties, the newest commit first.
    pub parties: Vec<Entry>,
    /// The parties of the whole list.
    pub total: u64,
}

impl Cdr {
    /// Reads the page `query` asks for
    /// (`POST {extensions}/demographic/party-list`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn party_list(
        &self,
        credential: &Credential,
        query: &PartyQuery,
    ) -> Result<PartyList, CdrError> {
        let mut request = Request::new(Method::POST, String::from("/demographic/party-list"));
        request
            .json_body(query, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        super::decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads what the list says of the party `uid`, `None` when the CDR lists
    /// no such party for the user.
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::party_list`].
    pub async fn listed_party(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<Option<Entry>, CdrError> {
        let query = PartyQuery {
            uid: Some(uid),
            limit: 1,
            ..PartyQuery::default()
        };
        let list = self.party_list(credential, &query).await?;
        Ok(list.parties.into_iter().next())
    }
}
